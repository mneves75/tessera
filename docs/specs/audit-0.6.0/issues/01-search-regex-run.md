# 01 — Search, regex and Run

Status: done (2026-11-29)
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`npp_regex/g_findLock:held-across-boost-find:ui-starvation`,
`crates/tessera/src/tessera_tools.rs:repaint_editor_overlays:highlight-regex-aggregate-unbounded`,
`npp_core/xml_tags:matched_tags_pos:find_close_angle-quadratic`,
`find_in_files:every-view-retained-without-aggregate-bound`,
`crates/tessera/src/commands/run.rs:run_line:bare-program-classified-against-document-folder`.

Files owned: `crates/npp_regex/**`, `crates/npp_core/src/{xml_tags/**,search/files.rs,run.rs}`,
`crates/tessera/src/{tessera_tools.rs,find_in_files.rs,commands/run.rs}`, their spec chapters,
ADR 0019, and ledger rows for `BoostRegExSearch.cxx`. `links::checked_file_target` is called as
it is; ticket 03 owns `links.rs`.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- Every added test was red on the unfixed code. A test that could not go red is listed as "not
  reproduced".
- The record's measurement is reported: one capped Boost find in release, case A sizes and case B
  from the v2-04 plan.
- `rustup run 1.98.1 cargo test -p npp_regex -p npp_core` passes, and so do `cargo test -p tessera`
  filters for `find_in_files`, `run`, `tessera_tools` and `matching`.
- `cargo clippy -p npp_core -p npp_regex -p tessera --all-targets -- -D warnings` is clean.

## Result

Branch `fix/a060-01`: 139d9378, 025b8250, a252dba0, merge of `feat/v0.6.0` 42772755, c07eabe8,
99bf13bb, d03569e0, and the commit that adds this section. Line numbers are at that commit.

### Per record

- `npp_regex/g_findLock:held-across-boost-find:ui-starvation`. `g_exceptionMessage` is
  `thread_local` (`crates/npp_regex/upstream/boostregex/BoostRegExSearch.cxx:276`, declared
  `extern thread_local` at `upstream/scintilla/include/BoostRegexSearch.h:14`). `SHA256SUMS`
  re-pins both files, and ledger rows are 72 and 76. No other file-scope static is shared by a
  find, so `g_findLock` is gone from `bridge/npp_regex.cpp`; the comment is at :350. ADR 0013:87
  is dated.
- `tessera_tools.rs:repaint_editor_overlays:highlight-regex-aggregate-unbounded`. A find that
  returns the complexity error caps its rule for that editor's buffer (`store_capped`
  `crates/tessera/src/tessera_tools.rs:702`, `scan_highlight_rules` :715). Because one capped find
  exceeded 100 ms (measurement below), the scan runs on a background task (`repaint_editor_overlays`
  :812, spawn :890). It applies only while the generation, buffer ID, buffer version and rules
  match (`apply_scan_outcome` :760). Review findings:
  - A repaint with the same buffer, version and rules keeps the scan in flight
    (`same_scan_in_flight` :839, `ScanTask::at_scanned_version` :289).
  - `save_rules` drops the capped state of rules that changed or were removed (:387).
- `npp_core/xml_tags:matched_tags_pos:find_close_angle-quadratic`. Each forward `>` scan stops at
  the previous candidate's scan (`close_angle_after`, `crates/npp_core/src/xml_tags.rs:460`,
  called at :434). Every existing `xml_tags` test result is unchanged.
- `find_in_files:every-view-retained-without-aggregate-bound`. A file with no hit is dropped as
  soon as it is searched. A file with hits keeps only its hit lines (`HitLines`,
  `crates/npp_core/src/search/finder.rs:66`/:74, `Found::lines` `search/files.rs:16`, and
  `FoundText` `crates/tessera/src/results.rs:136`). The walk reads a disk file once per
  `(dev, ino)` per search (`walk`, `crates/tessera/src/find_in_files.rs:420`). Review finding: a
  result is stored only under the `FileBinding` that the read opened (:453–:485), not the
  pre-open stat.
- `commands/run.rs:run_line:bare-program-classified-against-document-folder`. Only a target that
  contains `/` is classified as a document (`crates/npp_core/src/run.rs:395`); a bare name runs
  from `PATH`. A document target is canonicalized before `links::checked_file_target`
  (`crates/tessera/src/commands/run.rs:680`–:682; review finding), so a link to an app is refused.
  ADR 0019:23 and `docs/spec/09-macros-run-tools.md:442` are dated.
- Review P3: `cargo fmt` is clean. The two elapsed-time tests now assert ordering and state
  instead of wall-clock time:
  - `a_capped_find_does_not_hold_up_another_thread` uses a barrier and a completion flag.
  - `a_rule_at_the_complexity_cap_is_off_until_the_buffer_or_the_rule_changes` checks the
    capped state and the scan task.
- Text Filters (added to the ticket, `tessera-formal` FINDINGS-rpc.md §7, §9; reworked after
  the second Codex review). One thread drives the filter's three pipes without blocking
  (`FilterPipes` :1799, `pump` :1838, `poll()` with the deadline, `read_available` :1770). No
  reader thread is left behind, and returning closes every pipe end.
  - As soon as `waitid(WNOWAIT)` (`shell_exited` :1735) sees the shell exit, still unreaped, the
    group is killed and the shell reaped (`kill_process_group` :1719, call :1942). This happens
    before the drain, so a job the shell left can't hold a pipe open. Nothing is signalled after
    the reap.
  - A `waitid` error, `ECHILD` included, returns the error and signals nothing (:1950).
  - Output is complete at stdout's end of file. A failure also waits for stderr's end of file, or
    for the deadline, and reports what arrived. At the deadline the pipes close (:1972), so a
    helper outside the group that still holds one keeps nothing of the run waiting.
  - stderr keeps its first 64 KiB (`FILTER_STDERR_CAP` :59) and reads and drops the rest.
  - The deadline is a parameter of `execute_filter_command` (:1907); Tessera passes 15 s.
  - Spec: `docs/specs/bbedit-features/spec.md` MAC-FILTER-1.

### Red-first evidence

Each fix hunk was reverted in place and the test run, then the hunk was restored.

| Test | Revert | Red result |
|---|---|---|
| `npp_core` `xml_tags::tests::candidates_without_a_close_angle_read_each_byte_a_few_times` | `find_close_angle(result.end, bound)` back | "32016009 byte reads for 16003 bytes" |
| `npp_core` `tests/files.rs` `cp1252_file_is_found` (changed) | every view line kept | `lines` held the hit-free line 2 |
| `npp_regex` `a_capped_find_does_not_hold_up_another_thread` | `g_findLock` back around `FindText` | failed 6 of 6 runs: "200 fast+invalid finds should complete before the capped find finishes" |
| `tessera` `the_walk_keeps_no_file_without_a_hit_and_reads_each_file_once` | no read cache | "one read serves the three names" |
| same | hit-free files kept | names included the `none-*.txt` files |
| `tessera` `a_rule_at_the_complexity_cap_is_off_until_the_buffer_or_the_rule_changes` | no in-flight reuse | "in-flight scan should be reused" (3 vs 2) |
| same | `save_rules` keeps every cap | "disabling a capped rule clears its stale cap entry" |
| same | capped find on the UI thread (139d9378's shape) | "the capped find ran on the UI thread" |
| `tessera` `commands::run::tests::url_opens_not_executes` (changed) | bare name classified against the folder | left `Opened("/root/notes.txt")`, right `Ran` |
| same, `.app` half | canonicalize-free check (prior worker's log, 2026-11-28) | left `Opened("/Applications/Tessera.app")`, right `Refused(.., "an application")` |
| `tessera` `a_filter_leaves_no_member_in_its_process_group` (rewritten: the job holds the only writer of a FIFO the test reads, and the test signals nothing) | no group kill at the shell's exit | "the filter's background job outlived the run" |
| `tessera` `a_job_holding_stderr_does_not_hold_up_a_finished_filter` | 02bb815f's filter | `Err("Unix filter timed out waiting for stderr after 15 s")`, expected `Ok("ok\n")` |
| `tessera` `a_helper_outside_the_group_holding_stderr_is_cut_off_at_the_deadline` | 02bb815f's filter, with only the deadline parameter added | "Unix filter timed out waiting for stderr after 15 s", expected "Filter exited with 3: early" |
| `tessera` `stderr_past_64_kib_is_drained_and_the_report_keeps_the_first_64_kib` (replaces `a_filter_writing_200_kib_to_stderr_succeeds`) | stderr kept whole | the report held more than the first 64 KiB |

The 0.5.0 filter turned the removed `a_filter_writing_200_kib_to_stderr_succeeds` red with
"Filter exited with signal". The FIFO test and the 64 KiB test pass on 02bb815f, because
02bb815f already killed leftovers and capped stderr. Their red comes from the two reverts in
the table.

Not reproduced:

- `superseded_highlight_scan_does_not_apply_stale_highlights` stays green with the
  `scan_gen` check reverted. A superseding repaint replaces the editor's `ScanTask`, which drops
  the old GPUI `Task` and cancels its future before it can apply. The cancel flag, the
  `cancel_ui` check and the buffer-version check are further guards.
- The finding-2 race, where the file is swapped between the stat and the open, has no test
  seam.
- The `waitid` error path has no test. Making `waitid` fail with `ECHILD` needs another reaper
  of the filter's shell, such as a process-wide `SIGCHLD` ignore, which would disturb the other
  tests.

### Capped-find measurement

One `Searcher::find` (FindNext) in release on 2026-11-29, load average about 155:

| Case | Time | Result |
|---|---|---|
| A, 4,096 B | 1,738.8 ms | `Ok(None)` |
| A, 16,384 B | 20,645.0 ms | complexity error |
| A, 65,536 B | 15,517.4 ms | complexity error |
| A, 1,048,576 B | 13,446.7 ms | complexity error |
| B | 5,433.0 ms | complexity error |
| C | 20.5 ms | `Ok(None)` |
| D | 1.1 ms | `Ok(None)` |

The earlier worker's run was 2,556 / 28,579 / 24,234 / 22,079 / 6,974 / 329 / 1.4 ms. Both runs
exceed 100 ms, so the scan left the UI thread.

### Commands

Run from the worktree with the pinned toolchain, at the commit that adds this section:

- `rustup run 1.98.1 cargo test -p npp_regex -p npp_core`: 648 passed, 0 failed, 0 ignored (29 test binaries).
- `rustup run 1.98.1 cargo test -p npp_regex --test vendored`: 2 passed.
- `rustup run 1.98.1 cargo test -p tessera -- find_in_files run tessera_tools matching`:
  79 passed, 0 failed (979 filtered out).
- `rustup run 1.98.1 cargo clippy -p npp_core -p npp_regex -p tessera --all-targets -- -D warnings`:
  no warnings.
- `rustup run 1.98.1 cargo fmt --all -- --check`: clean.
- `python3 -I tools/vendor_zed.py --check`: all 9 vendored crates match Zed v1.28.1 plus their patches.

After the second review, the coordinator reruns the full suite on the merged branch. Runs on
this branch:

- `rustup run 1.98.1 cargo test -p tessera -- tessera_tools`: 8 passed, 0 failed
  (1052 filtered out).
- `rustup run 1.98.1 cargo clippy -p npp_core -p npp_regex -p tessera --all-targets -- -D warnings`:
  no warnings.
- `rustup run 1.98.1 cargo fmt --all -- --check`: clean.

### Open

- `file://` URLs in Run go to `Launch::Url` (spec chapter 09), not `checked_file_target`.
  Ticket 03 owns links.
- `a_capped_find_does_not_hold_up_another_thread` still depends on relative speed: 200 fast
  finds must finish before one capped find does.
- Wall-clock tests from 0.5.0, not added here, failed only on a saturated machine:
  - `search::tests::{adjacent,overlapping}_replacements_compose_in_linear_time`
  - the stall tests in `npp_core/tests/search.rs`
  - `session::garbage_and_huge_sessions_do_not_panic`
  - `xml_tags::a_long_tag_without_a_match_ends_at_once`
- c07eabe8 formats `plugin_rpc`, outside this ticket's files, and may overlap `feat/v0.6.0`'s own
  rustfmt commit.
