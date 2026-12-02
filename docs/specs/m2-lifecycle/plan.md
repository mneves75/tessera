# M2 plan: session and lifecycle

Written by the Fable planner on 2026-11-16, read against Zed v1.28.1 (`e8bc16a`) and Notepad++ v8.9.9;
nothing was built or run. Zed paths are under `crates/`, Notepad++ paths under `PowerEditor/src/`.
`T` = `rustup run 1.98.1 cargo test`. Verdict: **experiment first**. Decisions marked (R) were read,
not run; ticket 2 probes them before anything depends on them.

## Objective and acceptance

Notepad++'s `session.xml`, snapshot recovery, external-change questions, close and quit rules and two
views, on Zed. Done when:

- every ticket's tests pass and `./init.sh --app` is green;
- the 10 M2 map rows are performed and coverage is regenerated;
- the CHANGELOG's M2 "Not yet" items are gone;
- a live run lists each flow pass/fail: quit dirty, crash recovery, newer on disk, move and clone.

There is no Windows oracle, so SES and VIEW rows stay "unverified", as in M1.

## Findings that change the brief

1. **Save As needs no further Zed patch.** The approval moment is already Tessera's: M1's
   new-path callback in `documents::register` (since ADR 0018 it only refuses a file another tab
   has open; the save itself carries its buffer through the vendored `project`).
   `Bindings::binding_for` (`fs.rs`) calls `FileBinding::destination` only at write time.
2. **The untitled listing needs no patch.** "untitled" comes from `workspace/src/pane.rs:1937-1951`,
   reached only through Zed's own questions.
3. **The race fix is one line, but it is not enough.** An abandoned reload has already rebound the path
   in `Bindings::read`, so K1 would let the next save overwrite the external change.
4. **Zed reloads without asking** on `ReloadNeeded` (`language/src/buffer.rs:1809`, `:3130`, consumed at
   `project/src/project.rs:4130`), on `SaveIntent::Skip` (`pane.rs:2268-2276`), and on Discard Edits and
   Don't Save in `Pane::save_item`. VIEW-EXT-1's default asks first.
5. **Tessera does not own every close.** The tab's close button, middle click and tab menu call
   `close_item_by_id` directly (`pane.rs:3066`, `:2982`, `:3176`).
6. **A read-only buffer is never dirty to Zed.** `Buffer::is_dirty` returns false
   (`buffer.rs:2534-2537`) and `save_item` skips it (`pane.rs:2283-2288`), so edits made before Read-Only
   would drop out of the quit question and snapshots.
7. **The chapter is stale.** `03-editing.md`'s VIEW-REF-1 and "Implementation decisions (M2)" describe
   Scintilla and SwiftUI.
8. **Prerequisites sit on three unmerged branches.** `feat/m1-encodings` has the registry.
   `feat/m4-formats` has `formats/xml.rs`, a pugixml-faithful tree and writer. `feat/command-wave` has
   `menus.rs`, mapping Move and Clone to `MoveItemToPaneInDirection`.
9. **Upstream Zed `main` still has the race** at the same lines (checked 2026-11-16), so the vendored
   crate is long-lived.

## Decisions

| Topic | Chosen | Strongest rejected |
|---|---|---|
| Reload race | Vendored `language`, one hunk in `reload_impl`: `:1740` compares `this.version()` with `prev_version` (`:1691`), not `diff.base_version`. The else branch (`:1757-1767`) already keeps the text and sets `has_conflict`. `did_reload` and `buffer_store.rs:812-830` are untouched. Tessera commits a reload's binding only when the buffer adopts the text. | Tessera's own reload over the pub `diff`, `apply_diff`, `did_reload`: Zed's four callers (finding 4) would still race. |
| Rebasing | `vendor/zed/language/` is upstream byte for byte plus `vendor/zed/language.patch`. `tools/vendor_zed.py [--check]` rebuilds it from cargo's checkout of the pinned tag and runs in `init.sh`. The `Cargo.toml` writes out Zed's workspace keys, as `paths` does. | Hand-edited copy: the diff is unrecoverable at the next tag. |
| Silent reload (R) | Tessera's Load door (`Documents::reload`) refuses a claimed path unless Tessera armed that reload, before `Bindings::read`. Zed's task ends at `buffer.rs:1711` with the buffer untouched. | Hunks deleting both emits: the fallback if the probe shows side effects. |
| Detection (R) | Tessera's own `stat` on window activation (`observe_window_activation`; GPUI has no app-level hook) and on `pane::Event::ActivateItem`. Rules are pure in `npp_core` (`Buffer.cpp:430-602`); questions pass one prompt gate; the new time is recorded before asking. | Zed's `disk_state`: it lags the watcher. |
| Zed's conflict state (R) | A "No" acknowledges the new time through pub `did_reload`, keeping the saved version. | `SaveIntent::Overwrite` everywhere: Zed-owned saves stay uncovered. |
| Close questions (R) | Menu closes, Quit and window close run Tessera's sequence: `Save file "<name>" ?` (`Notepad_plus.cpp:2585`), the missing-payload wording (`NppIO.cpp:1241`), Yes through `Pane::save_item`, No through `Pane::remove_item` (`pane.rs:2106`, no reload). Zed-owned entries (finding 5) are reworded by `set_prompt_builder` (`gpui/src/app.rs:3102`). State rules hang on `RemovedItem`. Dirty means `has_unsaved_edits()`. | Vendored `workspace` (55,096 lines) with a hook in `save_item`: the fallback. |
| Quit | Snapshot, collect, close, write session (`NppBigSwitch.cpp:2935`), then `prepare_windows_to_quit` (`workspace.rs:12075`) on a clean workspace. Snapshot mode asks nothing only after each payload is read back. | Zed's question kept: wrong wording and no snapshot mode. |
| Snapshots | Every dirty document changed since its payload, not only the active one (SES-EX-3: Zed edits inactive buffers). Written by `safe_save`, in `backup/` at 0700/0600. | Active-only parity: a crash loses clone edits. |
| Restore (R) | Open the file, apply the payload as one forgotten transaction, take the format from the payload, seed the known time from the session. A missing file uses `DiskState::New` (`buffer_store.rs:728-736`). | Payload served at `open_sync`: the buffer would read clean. |
| `session.xml` | `npp_core::formats::session` on M4's `xml::Tree`; the archive's session tests ported. | A serde model: loses unknown XML. |
| Views (R) | Exactly two panes: `workspace::move_item` (`workspace.rs:12521`), `clone_on_split` (`editor/src/items.rs:880`), `Pane::set_can_split`, `activate_on_close: "history"`. | Zed's N panes: the session has two views. |

## Tickets

Tickets 0, 1 and 3 start now and run in parallel; 3 runs on `feat/m4-formats`. Tickets 2 and 4–10
wait for M1; 9 also waits for command-wave. Each named test fails before its change, except controls.

0. **Chapters.** `docs/spec/03-editing.md` re-based on Zed, SES-EX-3 in `session.md`, ADR 0015, the
   ledger row, and AGENTS.md's unsaved-work rule.
1. **Vendored `language`.** `vendor/zed/language*`, `tools/vendor_zed.py`, `Cargo.toml`, `init.sh`,
   `fs.rs`. Tests: `typing_during_reload_survives_and_stays_dirty` (flips M1's
   `reload_in_flight_replaces_typed_edit`), `reload_of_dirty_buffer_still_discards` (control),
   `dirty_then_typed_during_reload_stays_dirty`; `abandoned_reload_keeps_the_old_binding` runs after
   M1 merges (see the review below). Proof:
   `T -p tessera reload`; `python3 -I tools/vendor_zed.py --check`; `git diff Cargo.lock` changes only
   `language`'s source.
2. **Seam probes**, after M1 merges, together with ticket 1's `abandoned_reload_keeps_the_old_binding`
   (review of ticket 1) (`seams.rs`; a failing probe selects its fallback):
   `unarmed_load_leaves_buffer_untouched`, `zed_reload_cannot_consume_an_arm`,
   `acknowledged_time_silences_zeds_conflict`, `zed_close_question_shows_notepad_wording`,
   `remove_item_discards_without_reload`, `clone_shares_text_and_undo`, `emptied_pane_is_removed`,
   `payload_edit_is_dirty_and_undo_keeps_it`, `rename_rebinds_single_file_worktree`.
3. **`session.xml`, pure** (`crates/npp_core/src/formats/session.rs` and fixtures):
   `ses_01_round_trips_in_writer_order`, `unknown_xml_survives`, `ses_04_corrupt_primary_reads_backup`,
   `ses_ex_2_interrupted_recovery`, `ses_05_filetime_boundaries`, `garbage_and_huge_sessions_do_not_panic`.
4. **Snapshots** (`npp_core` naming, `crates/tessera/src/lifecycle.rs`):
   `ses_ex_1_same_basename_same_second`, `ses_06_payload_bytes_per_unimode`, `clean_again_deletes_payload`,
   `first_payload_rewrites_session`, `read_only_document_with_edits_is_snapshotted`,
   `backup_is_0700_files_0600`.
5. **External change** (`npp_core`, `lifecycle.rs`, `documents.rs`; map row Monitoring): `view_07_matrix`,
   `own_save_save_as_and_reload_ask_nothing` (control), `no_keeps_edits_dirty`,
   `deleted_no_closes_unasked`, `questions_are_serialized`, `monitoring_reloads_read_only_to_end`.
6. **Close and quit** (`lifecycle.rs`, `menus.rs`, `main.rs`; replaces
   `tessera_settings_keep_the_quit_prompt`): `quit_in_snapshot_mode_asks_nothing_and_keeps_every_text`,
   `quit_with_missing_payload_asks`, `quit_question_names_new_1`, `cancel_closes_nothing`,
   `no_zed_prompt_on_save_save_all_close_or_quit`, `save_as_from_inactive_view_saves_its_buffer`,
   `view_02_close_order`, `dont_save_then_typing_during_its_reload_keeps_the_tab` (review of ticket 1).
7. **Save As bound at approval**, beside 4–6 (`fs.rs`, `documents.rs`):
   `file_swapped_after_approval_is_refused`, `file_deleted_after_approval_is_refused`,
   `approval_replaces_a_stale_binding`.
8. **Launch restore** (map rows Load Session, Save Session): `ses_02_crash_two_dirty`,
   `ses_03_changed_original_asks_default_no`, `missing_file_with_payload_opens_dirty`,
   `kill_after_each_quit_step_loses_no_text`, `load_session_file_opens_its_tabs`.
9. **Two views** (`commands/view.rs`; map rows: both scroll syncs, `NppCommands.cpp:2792`, `:2810`, and
   zoom sync): `view_01_move_clone_only_tab_noop`, `view_03_last_tab_hides_view`,
   `third_pane_never_exists`, `sync_scroll_keeps_line_offset`.
10. **Rename and Change History** (map rows Rename, `NppIO.cpp:2097`; three history rows,
    `Notepad_plus.cpp:9379`): `rename_moves_file_keeps_unsaved_text`, `rename_untitled_refuses_used_name`,
    `next_change_walks_blocks_and_wraps`, `clear_history_empties_undo`.
11. **Exit.** `./init.sh --app`, coverage regenerated, CHANGELOG updated, live pass.

## Red-team (six months on)

1. **A Zed bump breaks the vendored crate.** Trigger: a workspace key or feature changes, or the hunk's
   context moves. Cost: bumps stall, or the race returns unnoticed. Experiment: ticket 1's script and
   tests against a newer Zed tag.
2. **A quit that asked nothing loses text.** Trigger: a kill or full disk between the payload and session
   writes. Cost: silent data loss. Experiment: `kill_after_each_quit_step_loses_no_text`, written before
   ticket 6's code.
3. **The registry and Zed's dirty and conflict state diverge.** Trigger: any external change followed by
   a Zed-owned save or close. Cost: Zed's prompts leak, or a save is refused. Experiment: ticket 2's
   probes, then a random external-change, edit, save and close interleaving against a pure model.

## Open questions and defaults

1. Merge order: M1, then m4-formats, then command-wave reach `main` before ticket 2.
2. SES-EX-3: yes.
3. Zoom sync: Zed's zoom is global, so the item is shown checked and disabled, as a recorded exception.
4. Change history: net edits since load; a line undone to its original is not a stop, unlike Notepad++.
   Margin markers go to M7.
5. `lang`, `Mark`, `tabColourId`, `map*`: preserved verbatim until M4–M6 restore them.
6. A restored document M1 opens read-only (ENC-EX-7): its payload opens as an untitled dirty copy.
7. Tab close button: it stays, reworded; hidden only if the probe fails and the vendored `workspace` is
   refused.

## Review of ticket 1 (Codex, 2026-11-16): carried into later tickets

- **Ticket 6, required test `dont_save_then_typing_during_its_reload_keeps_the_tab`.** After "Don't Save", text
  typed while that close's reload awaits I/O is lost: the cancelled reload is logged and swallowed
  (`project/src/buffer_store.rs:821`, `editor/src/items.rs:1070`), so `pane.rs:2442` approves the close and
  `pane.rs:2077` removes the item. Tessera's close sequence must not reload (plan: No through
  `Pane::remove_item`), or must recheck edits before removal.
- **After M1 merges, required test `abandoned_reload_keeps_the_old_binding`.** `fs.rs` installs the external
  file's binding while reading, before the buffer adopts it; a reload the patch rejects never rolls it back, so
  K1 no longer refuses overwriting that external version on its own.
- A rejected reload still fires `Reloaded` and resolves `reload()` as `Canceled` (logged at
  `project.rs:4130`, no dialog, no new reload): Tessera must tell notification from adoption.

## Deferred from M1 (owner, 2026-11-17): claim-table races on loads and reloads

These are from Codex's review of `feat/m1-fix4` at 96ea6be: P1, plausible, source-traced. They are recorded in ADR 0018 as
limits 3 and 4. Each is owed here as a red-first test that forces the interleaving with a gate, then its fix:

- **`two_loads_keep_their_own_reads`:** window A reads inode I at `p`; another program renames I to `q` and puts J at `p`;
  window B then reads J. Today `Documents::decode` refreshes every loading claim with that path, and a pending read keyed by
  path replaces A's. A third document's Save As onto `q` must be refused, and A must register I's bytes.
- **`a_reload_claims_the_file_it_read`:** A's reload reads J; another program moves J to `q` and puts K at A's path. Until
  adoption, a Save As onto `q` must be refused. Today reloads skip the door lock (`fs.rs`), and the remembered id moves only
  at adoption.

## Ticket 2 results (2026-11-17, after merging `feat/m1-encodings` at 277a0e6)

Run, not read. `feat/m4-formats` and `feat/command-wave` are not merged on this branch.

- **Closed:** `abandoned_reload_keeps_the_old_binding` (991e494), `a_reload_claims_the_file_it_read`
  (a0b0788) and `two_loads_keep_their_own_reads` (c155681). Each failed before its fix. ADR 0018
  limits 3 and 4 record how they closed.
  - With one file open in two windows, the second window kept its old format, because a reload's
    read went to one document only. `one_file_in_two_windows_reloads_into_both` (cc7b708) shows
    the fix.
- **Probes that pass, so these (R) decisions stand:**
  - Silent reload: `unarmed_load_leaves_buffer_untouched`.
  - Close questions: `remove_item_discards_without_reload`, and
    `zed_close_question_shows_notepad_wording`.
    - The tab button's close reaches a test-local `set_prompt_builder`, with the closing tab
      active.
    - The builder must read the tab after Zed's pane update; reading it while building panics.
    - The vendored-`workspace` fallback is therefore not needed.
  - Views: `clone_shares_text_and_undo`, `emptied_pane_is_removed`.
  - Restore: `payload_edit_is_dirty_and_undo_keeps_it`.
  - All are in `seams.rs`, module `m2`.
- **Zed's conflict state holds only in part.**
  - `acknowledged_time_silences_zeds_conflict`: `did_reload` clears a conflict that comes from a
    newer file time.
  - `abandoned_reload_conflict_outlives_an_acknowledged_time`: it does not clear the
    `has_conflict` flag an abandoned reload sets (`buffer.rs:1766`). Only `did_save` clears that
    flag, and it emits `Saved`.
  - Ticket 5 must choose how a "No" acknowledges that case. The options are `did_save` with the
    saved version, which needs Tessera's `saved` handler to tell it apart from a real save, or a
    hunk in the vendored `language`, which needs a ledger row first.
- **Not written:**
  - `zed_reload_cannot_consume_an_arm` needs ticket 5's arm.
  - `rename_rebinds_single_file_worktree` needs ticket 10's rename.
- **Observed, not explained:** under `TestAppContext`, neither `FakeFs::insert_file` nor a real
  rename over the file changed an open buffer's `disk_state` within 4 s, although M1's tests rely
  on watcher-driven reloads of real files. The conflict probe sets the new time through
  `Buffer::file_updated`, as `BufferStore` does.

## Codex review of 5d021cc..0d335d2 and ticket 4 results (2026-11-17)

- **Codex findings, fixed after the m4-formats merge (6138c65) and 62f774b:** finding 4
  (29c6f76, the reload test now releases the writer while the decode is held), finding 1
  (8bb782d, a K1 binding per document; ADR 0018 limit 5 closed), finding 3 (12b640a, stamped
  bindings: an adoption never replaces a newer save's), finding 2 (23369d5, a read's copies end
  with the reload it served; residual in ADR 0018 limit 4).
- **Behavior change:** with one file in two windows, a dirty twin's save after the other window
  saved is refused by K1: its edits were made on the text before that save.
- **Ticket 4:** `npp_core::snapshot` and `crates/tessera/src/lifecycle.rs` (session.md,
  "Snapshots"). Tessera now takes the workspace's `libc` for `localtime_r`: already in the lock
  through `safe_save`, but a new dependency of the `tessera` crate.
- **Carried to ticket 6:** a dirty tab closed with Don't Save, or saved and closed between two
  moments, keeps its payload and map entry, and `session.xml` is not rewritten. Upstream deletes
  the payload at close (`FileManager::deleteBufferBackup`, `Buffer.cpp:1436`). Fix it at the
  close, not by sweeping buffers no window shows: a moment during quit would delete payloads
  snapshot mode needs. `Lifecycle::busy` stays set if a snapshot task is dropped: make it a drop
  guard before quit awaits or cancels one.
- **Carried to tickets 5 and 8:** a document with a path and no binding is refused
  (`Documents::save_binding`). One made for a missing file needs the `Absent` binding
  `FileBinding::destination` gives.
- **Not reproduced:** `pi_rpc`'s `drop_without_shutdown_stops_the_child` failed once at load
  average 17. Likely cause, from the code: `stop` sends SIGTERM a third of `DROP_GRACE` (about
  166 ms) after closing stdin, before the script's `echo eof` ran.
