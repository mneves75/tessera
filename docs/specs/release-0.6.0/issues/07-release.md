# 07 — Release 0.6.0

Status: open
Type: release
Owner: main session
Blocked by: 02, 04, 05, 06

1. **Version and docs.**
   - Bump the workspace version to 0.6.0.
   - Update `CHANGELOG.md`, `README.md`, `AGENTS.md`/`CLAUDE.md` (the SSD build path and the
     perf-probe feature), the affected `docs/spec/` chapters, `docs/specs/perf-hillclimb/spec.md`
     and the progress docs.
2. **Gates on one SHA.**
   - `KACHE_DISABLED=1 ./init.sh --app --formal --advisories` passes.
   - An independent review on the other model, plus the `reviewer` agent for the big change.
   - `security-gate` passes.
   - A Feynman report via `release report publish`, kept private and gated.
3. **Ship.**
   - Push the branch, merge to `main` with no `--delete-branch`, tag `v0.6.0`, push the tag.
   - `./build.sh --install`.
   - Run the installed app once and check it.
4. **Clean up only what this run created.**
   - The worktree and `feat/v0.6.0` (`git branch -d`).
   - The SSD folders `cargo-target-v060` and `buildroot-v060`.
   - Evidence is archived, not deleted.
   - Old `.scratch` proof folders in the main checkout are archived to the SSD with
     `move-verified`.
   - `.scratch/security-gate` and `.scratch/upstream` stay.
   - Then `cargo clean` of the main checkout's `target/`, then `devtrim` preview and apply.
5. Notify through maintainer notification. The final report lists everything excluded or unverified.

## Deviations

- **Tests below the complexity bar.** AGENTS.md asks for new tests only where cognitive
  complexity is above 5 or a regex is involved. The release integration review added three
  tests whose guarded code scores lower (`cccc --no-cache --min 0`):
  - `Launch::spawn` scores 2 and `Run::stop` scores 3 (`plugins.rs`). They are guarded by
    `a_stop_does_not_wait_for_a_start_in_progress` and `a_plugin_started_after_its_stop_is_killed`.
  - The Run dialog's `file:` arm is guarded by `a_file_url_passes_the_file_link_check`
    (`checked_document` scores 2).

  Each guards a trust boundary or a cross-thread ordering that a review found broken. Only a
  test catches a regression there, so they are kept.
- **A fourth test below the bar.** `open_file_takes_the_path_at_the_caret_and_only_a_file`
  (`commands/edit.rs`) guards `selected_file`, which scores 0, and the narrowed name at the
  cursor, which scores 7. It is kept because the command it guards did nothing at all for a whole
  audit cycle without any test noticing (ticket 08), and because the difference it pins — an
  existing folder is refused, a file opens — is invisible to the live sweep's one recipe.
- **`IDM_EDIT_OPENSELECTEDFILETOEDIT` is Tessera's again.** The command was Zed's until ticket 08;
  it moved to `commands/edit.rs` because Zed's resolution is the one EDIT-URL-1 turned off.
  It is counted as Tessera-performed in `docs/spec/command-coverage.md` (421, was 420).
- **A live gate batched by the machine, not the tree.** On `2090e14a` the display was locked, so
  the sweep read an empty menu bar and `init.sh` failed three checks that are timing- or
  state-sensitive (`killpg` refused, the ordering checker over its 93.8 s budget with the load
  above 300, `everystate` swept out of `.scratch/tools`). Each passed when re-run alone and the
  model checker was restored with `npm ci`. The final gates run on the final SHA, with the display
  unlocked.
