# 05 — Repaint, print and path-completion costs on the UI thread

Status: done (2026-11-29)
Perf before/after: pending coordinator measurement
Type: security (availability) and performance
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`tessera/highlight:paint_runs:per-run-objects-for-whole-buffer-lines-per-edit`,
`tessera/links:mark:whole-buffer-line-utf16-offset-table-per-scroll`,
`tessera/smart_highlight:paint:whole-document-occurrences-anchored-per-selection`,
`tessera/change_history:paint:whole-document-row-vectors-per-edit-ungated-by-large-file`,
`tessera/edge:paint:per-row-string-and-anchor-for-whole-buffer-per-edit`,
`tessera/marks:join_runs:linear-run-scan-per-deletion`,
`tessera/print:in_utf16:rust-utf16-vs-nsstring-leading-bom-range-exception`,
`tessera/print:paints:per-style-run-paint-vectors-and-attributes-unbounded`,
`tessera/commands/path_completion:show:ui-thread-stat-readdir-of-document-chosen-path`.

Each one does work proportional to the whole document, or a blocking file-system call, on the
UI thread. A hostile document can make that work large. The rule for all of them is the
Scintilla rule Notepad++ inherits: paint-time work covers the visible rows, and anything else
runs off the UI thread.

Files owned: `crates/tessera/src/{highlight.rs,links.rs,smart_highlight.rs,edge.rs,marks.rs}`,
`crates/tessera/src/commands/{change_history.rs,print.rs,path_completion.rs}`, the editing and printing chapters,
and ADR 0021's Path Completion line. Before changing a file, run `rg -n` to confirm it is the
module the record cites. If the record names a different path, that path is the one owned.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- **Nothing on screen changes.** Before and after the change, the per-row paint output for a
  fixture covers the same rows, colours and ranges: highlight runs, link marks, smart highlight,
  change history, edge and marks, in a 2,000-line mixed document with the viewport at the top,
  the middle and the end. A test compares the two outputs, or the existing paint tests do.
- Tests, red first, for code above complexity 5 or with a regex (measure with
  `cccc --no-cache --min 0`):
  - smart highlight on a 200,000-line document anchors at most the visible rows' matches;
  - `join_runs` touches only the runs that overlap the deleted range;
  - print with text starting with U+FEFF styles without an AppKit range exception, and every
    range it passes is within the `NSString` length;
  - Path Completion of a FIFO path, or a folder of 100,000 entries, returns to the run loop within
    the 250 ms limit, and the menu shows at most 4,096 entries.
- The perf harness from `docs/specs/perf-hillclimb/` records each repaint pass before and after,
  on its large fixture. The pass time per edit and per scroll falls, and the numbers go into
  `docs/specs/perf-hillclimb/spec.md`.
- `rustup run 1.98.1 cargo test -p tessera` passes for the touched modules, and
  `cargo clippy -p tessera --all-targets -- -D warnings` is clean.

## Result

Red evidence: each fix hunk reverted together in one build (`scratchpad/red.py`; each revert sits
in a different module, so each failure is attributable), test run alone by name, then restored
byte-identically (`git diff` compared before and after). Green: the targeted run below.

| Record | Change | Test | Red (fix reverted) | Green |
| --- | --- | --- | --- | --- |
| highlight `paint_runs` | `crates/tessera/src/highlight.rs:174` `styled_runs` merges adjacent runs of equal paint (`same_paint` :209); `:1659` `update_mixed_runs` rebuilds only the rows between the unchanged prefix and suffix | `adjacent_same_paint_styles_merge_before_runs` :3465; `mixed_font_edit_rebuilds_only_edited_rows` :3513 | 6 runs, expected 1; `rebuilt 6500 bytes` for a 3-byte edit | ok |
| links `mark` | `crates/tessera/src/links.rs:245` scroll within the same lines reuses the cache; `:171` a line over 64 KiB (`LONG_LINE_BYTES` :30) scans the visible part and 2 KiB each side (:205-211) | `scroll_in_same_lines_uses_cache_and_long_line_scans_window_only` :1092 | "scrolling inside the same visible lines must recompute nothing" | ok |
| smart_highlight `paint` | `crates/tessera/src/smart_highlight.rs:265` matches only in the visible rows (`visible_range` :230, at most `MAX_VISIBLE_LINES` = 400, `crates/npp_core/src/smart_highlight.rs:91`), again on scroll (`follow_scroll` :95) | `smart_highlight/tests.rs:168` `a_200k_line_document_anchors_only_visible_matches_and_updates_on_scroll` | "only visible matches anchored at top, got 200000" | ok |
| change_history `paint` | `crates/tessera/src/commands/change_history.rs:148` `visible_rows`; `:198` nothing in large-file mode | `margin_paints_visible_rows_only_and_skips_large_files` :533 | "off-screen row 450 must not be computed while at top: [0, 450]" | ok |
| edge `paint` | `crates/tessera/src/edge.rs:101` background mode marks the visible rows only (:126), again on scroll | `background_mode_marks_only_visible_rows_and_recomputes_on_scroll` :244 | "only visible rows marked at top, got 500" | ok |
| marks `join_runs` | `crates/tessera/src/marks.rs:172,178` binary search (`partition_point`) for the runs overlapping the deleted range | `join_runs_touches_only_runs_overlapping_deleted_range` :947 | "expected binary search (<= 128 probes), got 5006" | ok |
| print `in_utf16` | `crates/tessera/src/commands/print.rs:903` the `NSString` is built from the job's UTF-16 units (keeps U+FEFF); `:925` every range is clamped to its length | `leading_bom_styles_without_range_exception_and_merges_adjacent_paints` :1330 | process aborted with SIGABRT: "Rust cannot catch foreign exceptions", an Objective-C exception (its text is not printed; the range exception is the expected one) | ok |
| print `paints` | `crates/tessera/src/commands/print.rs:234` `coalesce_paints` merges adjacent equal paints; `:99` the job and attributed string are built off the main thread, fonts resolved on it (`Faces` :813, `face` :865) | same test, merge assert :1378 | covered by the abort above | ok |
| path_completion `show` | `crates/tessera/src/commands/path_completion.rs:167-169` stat and listing on the background executor, raced against the 250 ms limit (`LISTING_LIMIT` :24); `:105` reads at most 4,096 entries (`MAX_READ_ENTRIES` :21) | `fifo_and_large_folder_do_not_block_ui_and_cap_entries` :493 (FIFO, a listing stalled 400 ms, a 100,000-entry folder) | "the request returned before touching the file system" (listing ran inside the command) | ok |

Nothing on screen changes: `highlight.rs:3605`
`rows_on_screen_paint_what_whole_document_passes_paint` paints a 2,000-line mixed document with
the viewport at the top, middle and end, and compares per row the highlight runs, link marks,
smart highlight, change history, edge and marks with the whole-document pass. It passes with the
fixes and with them reverted (it checks identity, not cost, so it has no red state).

Complexity (`cccc --no-cache --min 0`, function with its closures): `join_runs` 27, `styled_runs`
10, `update_mixed_runs` 12, `links::mark` 49, `edge::paint` 13, `change_history::paint` 11,
`styled_text` 7, `listing` 8, `show` 7. The smart-highlight paint path in `tessera` is 1; its
test is the one this ticket lists.

Commands (pinned toolchain 1.98.1, kache bypassed), on the branch with `origin/feat/v0.6.0` at
3f397b24 merged in:

- `cargo test -p tessera -- highlight links smart_highlight change_history edge marks print path_completion`:
  104 passed, 0 failed, 1 ignored (`million_lines_first_paint_at_the_end`, a release measure), and 1
  passed in the second binary. Before the merges: 97 passed, 0 failed, 1 ignored.
- `cargo test -p npp_core`: 637 passed, 0 failed (25 binaries).
- `cargo clippy -p npp_core -p tessera --all-targets -- -D warnings`: clean.
- `cargo fmt --all -- --check`: clean.

Perf passes to move in `tools/perf/lag.py`: large-type covers the mixed-font highlight refresh and
link marking per edit; large-scroll covers smart highlight, edge, change history and link marking
per scroll.
