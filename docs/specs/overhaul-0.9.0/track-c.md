# Track C — explicit state machines, TLA+, durability residuals 8, 26, 35

Branch `overhaul/track-c` from `c6d46704` (v0.8.0). Formal findings: `docs/formal/FINDINGS-v09.md`;
model: `docs/formal/library-undo/`.

## What changed and why

### Residual 26 — Busy no longer consumes the library's undo

- `crates/agentnotes/src/library.rs`: `undo: Vec<Step>` became `UndoStack { steps, running }`.
  `UndoStack::start` reserves the newest file step (it stays on the stack) and hands out a clone of
  its `ops::Undo`; a list step is still popped and undone on the main thread, pushed back on a
  failed save as before. While an undo runs, `can_undo()` is false (menu item hidden, `undo_last`
  does nothing). `Library::run` (the old `perform` body, now shared by `perform` and
  `perform_undo`) settles the reservation on every exit: success → the step leaves;
  `Failed { refused: true }` → it stays; `refused: false` → it leaves (v0.8.0 behaviour); the
  early exits (no vault, no `NotesFs`, a dirty note that could not be saved first) → it stays,
  since nothing ran. The last one was a second, unreported way v0.8.0 lost the undo.
- `crates/agentnotes/src/ops.rs`: `Undo` is `Clone`. New `Failed { message, refused }`.
  `move_note`, `trash` and `undo` return it; their pre-move work moved into `prepare_move`,
  `prepare_trash` and `prepare_untrash`, whose errors are `refused` (lock `Busy`, taken name,
  binding, list save before the move). Any failure from the move on, rolled back or not, is
  `refused: false`: conservative, it keeps v0.8.0's drop for everything but a clean refusal.
  `From<String>` defaults to `refused: false`, so a new error path cannot re-offer an undo by
  accident. `rename` and `restore` keep returning `String`.
- `docs/formal/library-undo/`: new model (see README there), `EXPECT` wired the same way as the
  other folders (`check.sh` discovers every folder with an `EXPECT`; `check.sh` itself needed no
  change).

### Residual 35 — the import waits for the exclusion list to be durable

- `crates/notes_core/src/meta.rs`: `PathList::save_locked_durably` and `MetaError::Unsynced`.
  `save_locked` and the new method share `write_locked`, which now returns the `safe_save::Saved`
  that `save_locked` used to drop.
- `crates/notes_core/src/import/mod.rs`: the list save before the first note, and the list save
  before a note goes to a new name (`WriteFailure::Taken` path), use `save_locked_durably`.
- Decision — an unsynced list stops the import before any note (`ImportError::Meta(Unsynced)`).
  Reasoning: the list is already published (readers and snapshots see it), only its durability is
  unknown. Going on risks the exact failure the residual names (a flagged note durable, its
  exclusion not). Stopping costs a retry; the list written only adds exclusions, which keep notes
  away from agents and never expose one, so leaving it is safe. A file system that cannot sync a
  directory answers EINVAL, which `safe_save` already counts as synced, so the refusal does not
  fire on volumes that simply lack directory sync; it fires only on a real I/O failure.

### Residual 8 — the folders a move changes are fsynced

- `crates/safe_save/src/lib.rs`: `sync_folders(&[fd], seams)` fsyncs each folder, each one tried,
  through `Step::FolderSyncing` (so `safe_save::fault::Point::FolderSync` reaches it from callers'
  tests), EINVAL counted as nothing to sync, first other errno returned as `strerror`.
  - `rename_bound` → `Result<Saved, SaveError>`; syncs the target folder and the source folder
    (once when they are the same folder) after the moved entry is checked.
  - `trash_bound_with` → `Trashed` gains `unsynced`; syncs the Trash and the folder the entry
    left.
  - `restore_trashed` → `Result<Option<String>, c_int>`; syncs the destination and the Trash.
  - No failure after the rename fails the operation; K1–K10 checks and descriptor binding are
    untouched (the syncs use the descriptors already held; no path is resolved again).
- Callers migrated: `agentnotes::ops` (logs), `crates/tessera/src/fs.rs` File › Rename (logs;
  outside owned files, 6 lines), `crates/run_workspace/src/apply.rs` (`Ok(())` → `Ok(_)`, outside
  owned files, one token). `safe_save::write_into`'s own two-step sync loop was left as it is
  (out of the rename/trash/restore scope); it could call `sync_folders` with per-step seams later.

## Strongest rejected alternatives

- Residual 26: pop the step and push it back on top after a refusal (smallest diff).
  `MutPushOnTop.cfg` (exit 12, `NewestOnTop`) shows a rename made while the undo ran ends up below
  the refused step, so Desfazer undoes out of order. Reserving in place keeps time order and also
  blocks a second concurrent undo, which popping allowed.
- Residual 35: carry on and warn (as a note write's own `unsynced` does today). Rejected: the
  warning arrives after the very note the residual is about has been written.
- Residual 8: put `unsynced` in a new wrapper type for all three functions. Rejected for churn:
  `Saved` already is that wrapper for a rename (binding + unsynced); `Trashed` already is what a
  trash returns; `restore_trashed` returns nothing else.

## Tests (cognitive complexity of the guarded code, `cccc --no-cache --min 0`)

| Test | Guards | cccc | Negative control |
|---|---|---|---|
| `agentnotes` `library::tests::an_undo_refused_while_the_vault_is_busy_stays_offered` | `Library::run` + its spawned closure (7), `undo_last` (5), `UndoStack::start` (4) | 7 | Mutant of `UndoStack::settle` dropping the step on a refusal (v0.8.0's outcome): FAILED at `library.rs:1513` "Desfazer was not offered again after the vault was busy"; passes restored |
| `notes_core` `import::tests::an_unconfirmed_exclusion_list_stops_the_import_before_any_note` | `import_notes` (86), `PathList::write_locked` (7) | 86 | v0.8.0's `save_locked` at both import call sites: FAILED (`mod.rs:2406`, the import returned `Ok` and wrote the note); passes restored |
| `safe_save` `tests::rename_bound_reports_a_folder_sync_failure_after_the_move` | `rename_bound` (10) | 10 | `sync_folders` returning `None` without syncing: all three FAILED (`tests.rs:3461`, `:3496`, `:3515`); pass restored. At c6d46704 they do not compile (`rename_bound` returned `FileBinding`, `Trashed` had no `unsynced`, `restore_trashed` returned `()`): there was no way to report a sync |
| `safe_save` `tests::a_move_to_the_trash_syncs_both_folders` | `trash_bound_with` (12) | 12 | as above |
| `safe_save` `tests::a_restore_from_the_trash_reports_a_folder_sync_failure` | `restore_trashed` (3) + `sync_folders` (3) | 3 | as above |

The restore test guards code at complexity 3, below the repository's bar of 5; it is kept because
the task asks for tests for residual 8's three paths, and it is the only proof `restore_trashed`
syncs (it has no seam besides the fault hook). Drop it if the bar wins.

`rename_bound_moves_the_bound_file_and_binds_its_new_name` was migrated to `Saved` and also checks
`unsynced == None`.

## Commands run and results

Environment: `KACHE_DISABLED=1`, `CARGO_TARGET_DIR=$HOME/Library/Developer/Tessera/wt-c`, pinned
1.98.1 toolchain first on `PATH`; machine load 90–200 during the runs.

| Command | Result |
|---|---|
| `rustup run 1.98.1 cargo test -p safe_save` | ok, 135 passed |
| `rustup run 1.98.1 cargo test -p notes_core` | ok, 66 + 7 passed |
| `rustup run 1.98.1 cargo test -p agentnotes` | ok, 124 passed |
| `rustup run 1.98.1 cargo test -p run_workspace` (touched: `apply.rs`) | ok, 82 + 7 passed |
| `rustup run 1.98.1 cargo fmt --all --check` | clean |
| `rustup run 1.98.1 cargo clippy --locked -p safe_save -p notes_core -p agentnotes -p run_workspace --all-targets -- -D warnings` | clean |
| `rustup run 1.98.1 cargo clippy --locked -p tessera --all-targets -- -D warnings` (touched: `fs.rs`) | clean |
| `EVERYSTATE=… docs/formal/check.sh` | 80 model checks match their EXPECT (77 existing + 3 new) |
| `docs/formal/check.sh docs/formal/library-undo` | `LibraryUndo` exit 0 (46 distinct / 91 generated); `LibraryUndoAsShipped` exit 12 `UndoNeverLost`; `MutPushOnTop` exit 12 `NewestOnTop` |
| negative controls (mutants via a scratch script, files restored from `HEAD` afterwards) | see the Tests table |

Not run: `cargo test -p tessera` (only a 6-line logging/`.binding` edit in `fs.rs`, compiled
by clippy `--all-targets`), `./init.sh`, a live app run.

## Survey: implicit state machines left as they are (not converted)

| Where | Flags | States they encode |
|---|---|---|
| `crates/agentnotes/src/library.rs:55` + `:61` | `stale: bool`, `loading: Option<Task<()>>` | idle / loading / loading-then-reload; `stale` only means something while `loading` is `Some` |
| `crates/agentnotes/src/library.rs:66` + `:70` | `renaming: Option<…>`, `trash: Option<Vec<PathBuf>>` | notes / renaming / showing Trash; exclusivity enforced by guards in `start_rename`, `trash_selected` (`trash.is_some()`), not by the type |
| `crates/agentnotes/src/agent/mod.rs:53-56` | `counting: Option<Task>`, `busy: Option<Task>`, `notice`, `run: Option<Run>` | agent panel: counting scope / starting / running / idle with notice |
| `crates/agentnotes/src/preview/view.rs:183-185` | `last_synced_block`, `suppress_editor_scroll_sync: bool`, `preview_scroll_sync_scheduled: bool` | scroll-sync handshake between editor and preview (idle / scheduled / suppressing echo) |
| `crates/agentnotes/src/export/html.rs:260-263` | `in_table_head`, `in_table_body`, `in_code_block` | block context; head and body are mutually exclusive but both representable |
| `crates/agentnotes/src/export/png.rs:157-164`, `export/pdf.rs:411-420` | `in_code_block`, `in_table_head`, `in_cell`, `item_emitted` / `item_has_emitted` | block context of the Markdown walker, duplicated in two renderers |
| `crates/run_workspace/` | none found outside tests beyond `apply.rs`'s `UndoState` / `RebaselineState`, which v0.8.0 already made explicit | — |

## Proposed `docs/SECURITY.md` text (Known residuals)

Replace residual 8 with:

> 8. **Renames and their folder fsync:** `rename_bound`, Trash moves and `restore_trashed` fsync both folders they change once the move is made. A failed sync does not fail the move, which already happened: it is reported as `Saved::unsynced` (`Trashed::unsynced`, `restore_trashed`'s `Ok(Some(reason))`), and Agents Notes and File › Rename only log it; a power cut after such a failure can still undo the move. `run_workspace` ignores the report. A folder created for the move (`Trash/`, `.agentnotes/`) is not synced into its parent.

Replace residual 26 with:

> 26. **The library's undo while the vault is busy:** an undo refused before it changed anything (the vault lock held by a snapshot, an import or the CLI, a taken name, a list that cannot be saved) stays offered, in its place in the stack (`docs/formal/library-undo`). An undo that failed after it started moving the note is dropped, as before; the note stays wherever the failure left it. No second undo starts while one runs.

Replace residual 35 with:

> 35. **An exclusion confirmed before its note:** an import confirms the exclusion list's folder `fsync` before it writes any note, and stops with nothing written when the system does not confirm it (the list written stays; it only adds exclusions). A `.agentnotes` folder the import creates is not synced into the vault root, so in a fresh vault the first list can still be lost with its folder in a power cut. A note move saves its list without waiting for that sync (FINDINGS-v09 V9-1).

Proposed `CHANGELOG.md` lines (0.9.0, Fixed):

> - Agents Notes: Desfazer stays offered after an undo the vault refused because a snapshot or import held it (residual 26).
> - Agents Notes import: stops before writing any note when the exclusion list's folder sync fails (residual 35).
> - Renames, moves to the Trash and restores from it fsync the folders they change (residual 8).

Proposed `AGENTS.md` count change: "4 new TLA+ formal models (77 total checks)" describes 0.8.0;
0.9.0 adds `library-undo` (3 checks), so the suite is 80 checks if no other track adds any.

## Open questions

1. V9-1 (note move list not waited for) and V9-2 (new folders not synced into their parent) are
   the same class as residual 35; fixing V9-1 is a two-line change in `NoteMove::cover` /
   `exclude` (`save_locked_durably`), outside Track C's owned files. Owner's call.
2. `Failed::refused` is conservative: a move that failed and was rolled back (e.g. `EEXIST` at
   `restore_trashed` after the pre-check) drops the undo, as v0.8.0 did. Re-offering it would
   need a per-error proof that the rollback left the vault as it was.
3. Should `run_workspace::apply` surface `Trashed::unsynced` like it surfaces `Saved::unsynced`
   (V9-3)?
