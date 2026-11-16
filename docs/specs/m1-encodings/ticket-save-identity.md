# Save identity: vendor Zed's save so every write carries its buffer (M1, owner decision 2026-11-16)

Commit this file as `docs/specs/m1-encodings/ticket-save-identity.md` in ticket 1.

## Why
Zed's save gives Tessera's `Fs` only (path, text, line ending, encoding, has_bom). Tessera guesses the writer from the bytes and from whoever owns the path now. Four fix rounds failed on that cause (Codex m1c-m1f). A write delayed across an ownership change goes out in another document's format, or raw. Owner rule: vendor Zed's save path, so each save hands Tessera the buffer identity taken when the save starts.

## Codex m1f findings (they're not in the repo; tests must cover them)
1. P1: A owns P and starts a Save As to Q. While tagged, A's ordinary save of P captures FF FE bytes and waits. Q succeeds, A moves to Q, the slot frees. In another window, B opens P (same text), converts it to another format and claims R. A's delayed write to P then picks B through `owns(document)` and is written in B's format. Zed captures the encoding before awaiting the write (buffer_store.rs:404).
2. P1, the same with a UTF-8 BOM write: A's ordinary save of P starts before tagging and is held; A's Save As to Q completes; B opens P in another window and converts identical text; A's write is encoded from B's snapshot.
3. P2: a Save As that never writes (pane.rs:2496 worktree error, pane gone) leaves the claim, so every other buffer gets Busy forever.
4. P3: the generator's oracle accepts any format the document ever showed (interleave_tests.rs:120).
Also: seed 0x6e8e2f9b3fe24713 (`second_save_as_orphans_a_held_write`, e72c8f8): one buffer's second Save As replaces its own pending claim, and the first's held write lands raw.

## Design (option c)
Vendor only `project` (vendor/zed/project, patched via vendor/zed/project.patch, the way vendor/zed/language is kept). The patch adds a gpui `Global`:
`BufferWriter(Arc<dyn Fn(&Entity<Buffer>, &Entity<Worktree>, Arc<RelPath>, bool /*save as*/, &mut App) -> Task<Result<Arc<File>>>>)`.
`save_local_buffer` (buffer_store.rs:389-455) calls it in place of `worktree.write_file` when the global is set; otherwise upstream's call stands. It's a Global, not a static, because tests share a process.
- Tessera's writer captures the snapshot and format in the same synchronous turn as Zed's `version` (buffer_store.rs:402-406). It encodes with `doc::encode`, then writes through one function shared with the Fs door: `gate::pass`, the `saving` lock, `Bindings::write`, safe_save. Then it repeats `write_file`'s tail (worktree.rs:1885-1917: absolutize, as_local_mut, refresh_entry, File::for_entry, is_path_private, all public, and re-exported by project).
- `Fs::save`/`Fs::write` refuse a path that a document owns. Otherwise they write raw through `Bindings::write`. A save that bypasses the hook onto an open document is refused, never written raw.
- Delete from documents.rs:
  - SAVE_AS_TAG, SAVE_AS_BUSY, Document.save_as, State.tagged, State.untag and its task;
  - Unclaimable, claim_save_as, release_save_as, retag and its callers, released's slot clearing;
  - all of `outgoing`'s inference (BOM/FF FE stripping, held, claims, the snapshot text search, the CRLF un-expansion);
  - Refusal::{Unmatched, Contested}, rope_equals, register_untitled's set_has_bom(true).
  `file_changed` shrinks to "the document's path is the buffer's". In fs.rs, delete the save_as sniff and the release.
- Add `begin_save(buffer, save_as, path, cx) -> Result<Ticket, Refusal>`, covering an unknown document, read-only, lossy, and a file open in another tab when save_as is set. Add `wrote(&Ticket)`, which records for the writer only. `written` gains its path, so a late write elsewhere never vouches for the current file in saved() or reload().
- Keep the read door's BOM prefix (documents.rs:427).
- Save As onto a file open elsewhere is still refused (NppIO.cpp:2048-2088). The panel callback checks other documents' paths statelessly, and begin_save repeats the check. Nothing is claimed before save_local_buffer, so pane.rs's exits that never write leave no state.
- Decisions:
  - Two concurrent Save As are allowed; Busy and ENC-SAVEAS-1's "not started" sentence go.
  - A held save landing after its buffer moved is written in its captured format, and `written` isn't recorded for the moved document.
  - The read side (`Documents::reload` .find() by path, Bindings keyed by path) is out of scope: add an M2 ticket file.

## Tickets, in order; commit each
P = `KACHE_DISABLED=1 CARGO_TARGET_DIR=$HOME/Library/Developer/Tessera/cargo-target rustup run 1.98.1 cargo test --offline -p tessera`
1. Vendor `project`, unpatched.
   - The ledger row in docs/spec/portability-ledger.csv comes first, then ADR 0018.
   - Generalize tools/vendor_zed.py and its test from `CRATE = "language"` to a list. Red first: a vendor_zed_test.py case for `project`.
   - Add the Cargo.toml patch line.
   - Proof: `python3 -I tools/vendor_zed.py --check`; `cargo tree -i project` shows exactly one `project`; `P --no-run`.
   - The first build is cold (about 7 min, the target was just cleaned).
2. Red tests, marked `#[ignore = "defect at e72c8f8"]`:
   - `held_own_save_survives_save_as_and_a_twin_convert` (BOM, m1f 2);
   - `held_save_as_survives_second_save_as_and_a_twin_convert` (FF FE, m1f 1);
   - `save_as_that_never_writes_leaves_nothing` (cancel the panel; separately drop the save task at a held door; then A's next Save lands, and another document's Save As onto that path succeeds);
   - the existing `second_save_as_orphans_a_held_write`.
   Rewrite `held_save_as_write_lands_in_its_own_format` and `owner_save_keeps_its_format_while_a_save_as_claims_its_file` through Project::save_buffer / save_buffer_as with gate::hold, keeping their names and disk assertions.
   Proof: `P -- --ignored <names>` fails on the byte assertions.
3. The patch and the writer:
   - vendor/zed/project.patch, freezing the hook signature here. Afterwards iterate only in crates/tessera, because every edit under vendor/zed/project rebuilds project and its ~15 dependents.
   - `TesseraFs::install` beside main.rs:103 and :662, begin_save, write_document.
   - A new seam probe `hooked_save_matches_write_file`: the returned File and buffer state match upstream's on RealFs.
   Then un-ignore. Proof: the full P, before deleting anything. Also run `reload_of_its_own_save_keeps_the_format`, `symlinked_path_saves_in_its_format` and `tab_shows_file_name_after_save_as`.
4. Delete per the design, and migrate the tests bound to the old API. The BOM-at-Fs::write probes (seams.rs:405, :631) go.
   - Proof: P; `rg 'SAVE_AS_TAG|retag|tagged|claim_save_as' crates` is empty.
   - Vacuity check: comment out `install`, and the named tests must go red on bytes. Restore it.
5. The generator oracle:
   - A test-only door journal records (seq, writer id, path, landed bytes).
   - The oracle expects encode(text, format), with the format the test itself sampled for that writer at its last sample before the save's seq. Never read the ticket.
   - Steps 19-20 become a cancelled or dropped Save As, and `claimants` goes.
   - Proof: `TESSERA_INTERLEAVE_SEEDS=300 P random_interleavings`. Control: temporarily reintroduce routing by path owner, and the oracle line must fail.
6. Docs: ENC-SAVEAS-1 (05-encodings.md:247-285), plan.md's "Save identity", the AGENTS.md fs.rs rule, the CHANGELOG Unreleased. Proof: `./init.sh` passes.

## Red team (check early)
- The manifest generator chokes on `project`, or cargo ends up with two `project` crates. Ticket 1 is the experiment.
- The mirrored tail diverges for a single-file worktree, a symlink or an excluded path. The seam probe and the three named tests right after ticket 3 catch it.
- The suite goes green vacuously. The ticket 4 and ticket 5 controls catch that.

## m1i follow-up (owner decision 2026-11-16)

The raw-user-mutation rule and guard lifetime in ADR 0018 supersede this ticket's
original raw Fs policy and BufferWriter return signature. The hook now returns
`Task<Result<(Arc<File>, Box<dyn Any>)>>`; the opaque guard lives through Zed's
adoption and `did_save`, and drops on cancellation even after the writer succeeded.
Each load and Save As has a unique id. Pending loads block the file's owner too.
Deleted-path identity resolves existing ancestors and compares NFC with the volume's
case rule. The caller audit found Rename, Move to Recycle Bin and Save a Copy As
already missing/disabled, with no performed implementation to migrate.

Regressions: `m1i_adoption_releases_only_its_save_id`,
`m1i_pending_load_blocks_its_owner_save`,
`m1i_deleted_unicode_and_parent_aliases_stay_claimed`,
`m1i_drop_after_successful_tail_releases_claim`,
`m1i_raw_mutations_are_confined_to_internal_folders`, and safe_save's
`deleted_unicode_names_and_parents_keep_file_identity`.

### Fix-round execution receipt

- All four reported race regressions were observed red before their fixes; raw
  unclaimed user writes were also observed succeeding before confinement.
- The five `m1i_` Tessera regressions passed (5 passed, 0 failed) after the core fix.
  Full Unicode case folding was then tightened with an additional red/green
  safe_save test for Greek final sigma; both Unicode crates were already
  present in the locked graph, so no new package version was downloaded.
- Final `cargo clippy --offline --workspace --all-targets -- -D warnings`: exit 0.
- `python3 -I tools/vendor_zed.py --check`: both vendored trees match;
  `python3 -I tools/vendor_zed_test.py`: 9 passed.
- Last full Tessera run: 110 passed, 1 failed, 0 ignored. The failure was
  `unfinished_watcher_reload_never_keeps_a_later_conversion` (reload count 1,
  expected 0). The unchanged assertion passed when run alone against both the
  pre-fix and post-fix executables. Its cause is not established by those reruns.
  That full run preceded the final full-case-folding and Clippy-only adjustments;
  it is not proof of the final source state.
- Final safe_save run: 76 passed, 1 failed, 0 ignored. The unchanged real-volume
  test `enc_save_1_2_the_volume_reports_its_free_space` received
  `important usage: Some(0)`. The new identity/containment tests all passed.
- The final full Tessera rerun, 300-seed proof and `./init.sh` remain unrun: shared
  host free space fell below AGENTS.md's 20 GB build-output gate (13.68 GB at the
  final Clippy result). No shared build output was cleaned and no foreign process
  was stopped. Owner approval is required before further bulky builds below that
  threshold. This round is an implementation handback, not full acceptance.
- No tests were deleted. The old normalization-gap assertion was migrated to the
  newly required NFC identity; the raw-directory test now expects the shared
  boundary's refusal on a folder holding an open document.

- Commit blocked: `git add` failed creating
  `/Users/mneves/dev/PROJETOS/notepad++_macos/.git/worktrees/wt-m1fix4/index.lock`
  with `Operation not permitted`, despite the declared writable Git root. No files
  were staged, no commit was created, nothing was pushed, and HEAD remains d930af6.
  Intended commit: `fix(save): confine raw mutations and bind claims to their lifetimes`.
  The commit body should retain the proof failures above and note that no tests were
  deleted (the NFC-gap and raw-directory expectations were migrated).
