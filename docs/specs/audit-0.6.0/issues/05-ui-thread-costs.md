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
| path_completion `show` | `crates/tessera/src/commands/path_completion.rs:167-169` stat and listing on the background executor, raced against the 250 ms limit (`LISTING_LIMIT` :24); `:105` reads at most 4,096 entries (`MAX_READ_ENTRIES` :21) | `fifo_and_large_folder_do_not_block_ui_and_cap_entries` :493 (FIFO, a listing stalled 400 ms, a 100,000-entry folder; replaced in round 2) | "the request returned before touching the file system" (listing ran inside the command) | ok |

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

### Round 2: the Codex review's findings

Red evidence: mutation sets A to E (`scratchpad/a05r2/red.py`), each applied, built, every test
run alone by exact name, then restored; `git diff` hashed the same before and after
(351c94c0). Within a set each mutation sits in a different hunk and reds a different test.

| Finding | Change | Test | Red (mutation) | Green |
| --- | --- | --- | --- | --- |
| P2 folds | `crates/tessera/src/highlight.rs:1307` `shown_rows`: the buffer rows each display row starts and ends on, so rows a fold hides are skipped; smart highlight (`smart_highlight.rs:228`), edge, change history and link marking (`links.rs:166`, a run of shown rows per stretch) use it through `rows_on_screen` :1336 | `smart_highlight/tests.rs:168` `a_fold_on_screen_searches_only_the_lines_shown`; `links.rs:1468` `a_folded_long_line_is_not_scanned` | A/M1, hidden rows counted as shown: "searched 400343 bytes for 41.4375 lines on screen"; "scanned 2094 bytes with the long line folded" | ok |
| P2 links long line at a fold | `links.rs:185` display points clipped to the row; a long line a fold cuts into is scanned within the screen's width of the fold (`window_bytes` :153) | the links tests above | (part of M1) | ok |
| P2 path completion, one lookup | `commands/path_completion.rs:91` `Lookups`: a busy flag (:245) refuses a request while a lookup runs; the lookup runs on a thread of its own (:258), not GPUI's shared executor | `a_lookup_runs_alone_off_the_ui_thread_and_answers_only_its_request` :624 (a lookup held before the file system) | A/M4, no flag: "one lookup at a time, left: 2, right: 1"; B/M8, on GPUI's executor: "1 lookups never started" (the held lookup blocks the thread it shares, 30 s timeout) | ok |
| P2 change history | `commands/change_history.rs:248,254` `edits_since_in_range` per shown run; `mark_edits` :164 takes rows relative to the run | `scrolling_untouched_rows_walks_no_edits` :529 | A/M2, `edits_since`: "no edit is walked over untouched rows, left: 1000, right: 0" | ok |
| P2 mixed-font refresh | `highlight.rs:1778` `changed_styles` diffs the style bytes where the edits since the cache moved them (equal 256-byte blocks skipped); `update_mixed_runs` :1857 rebuilds only those stretches and moves the other runs; the cache and the overlay share the runs (`Arc`, `MixedCache` :435), never copied; the counter (`MixedWork`) covers the whole refresh: style bytes read, bytes rebuilt, runs copied | `mixed_font_edit_rebuilds_only_edited_rows` :3743, now with two edits 480 rows apart | A/M7, stretches joined: "rebuilt: 6243" for two 3-byte edits; B/M9, the cache held while updating: "no run is copied, left: 2500" | ok |
| P3 layout | `highlight.rs:1355` `repaint_on_layout`: smart highlight, edge, change history and links repaint when the editor's layout or the window's bounds change | `edge.rs:230` `a_resize_paints_the_rows_it_brings_up` | A/M3, edge without it: "rows up to … painted" assert fails after a resize | ok |
| P3 request id | `path_completion.rs:290` an answer opens the menu only for the editor's latest request and when no other menu opened since | same test, steps 2 and 3 | C/M10, no request check: "the superseded answer is dropped, left: Some(2), right: None"; D/M11, no menu check: "the late answer leaves the other menu, left: Some(2), right: Some(1)" | ok |
| P3 inspection cap | `path_completion.rs:183` `inspect`: at most `MAX_READ_ENTRIES` entries inspected, failed ones included | `the_inspection_cap_stops_a_listing_of_failed_entries` :760 (10,000 entries, one in ten readable) | A/M5, no cap: "left: 10000, right: 4096" | ok |
| P3 print clamp | `commands/print.rs:930` (unchanged); `painted_at` :1148 reads the attribute back | `leading_bom_styles_without_range_exception_and_merges_adjacent_paints` :1353, an overlong paint `len-3..len+100` (:1387) styles the last 3 units and not the one before | A/M6 and E (with a marker printed just before the overlong job): marker printed, then "Rust cannot catch foreign exceptions", SIGABRT | ok |

The mixed-font full compare stays: Lexilla reports no restyled range, and finding one would
change `crates/lexilla`. Measured optimised (a temporary `lexilla` release test, since removed,
on 52,428,768 bytes of C++): reading every style byte takes 37-40 ms per refresh and comparing
them 1.1-1.5 ms (five runs). The read dominates; a bulk style copy in `crates/lexilla` would cut
it and is left out of this ticket.

Residuals: `highlight.rs` `painted_range` still spans the rows a fold hides (lexer paint was not
in the finding); `edits_since_in_range`'s cursor still steps the edited fragments before the
range; a dock or panel resize without a window resize waits for the next notify; a refused path
request shows nothing; `Lookups.latest` keeps one entry per editor ever used.

Complexity (`cccc --no-cache --min 0`, with closures): `changed_styles` 15, `update_mixed_runs`
22, `shown_rows` 6, `links::mark` 38, `change_history::paint` 18, `edge::paint` 13,
`path_completion::show` 12, `inspect` 5 (its test is one the review asked for).

Commands (pinned toolchain 1.98.1, kache bypassed, `CARGO_TARGET_DIR` on the internal disk):

- `cargo test -p tessera -- highlight links smart_highlight change_history edge marks print path_completion`:
  109 passed, 0 failed, 1 ignored, and 1 passed in the second binary (four runs, the last after
  `cargo fmt`).
- `cargo test -p npp_core`: 637 passed, 0 failed (25 binaries).
- `cargo clippy -p npp_core -p tessera --all-targets -- -D warnings`: clean.
- `cargo fmt --all -- --check`: clean.

### Round 3: the Codex review of round 2

Red evidence: sets R1 to R7 (`scratchpad/a05r3/red3.py`), one mutation each (R6reopen also turns
the step before it into a dismiss), applied, built, the test run alone by exact name, then
restored; `git diff` hashed the same before and after (d0bb4c9e, before `cargo fmt`).

| Finding | Change | Test | Red (mutation) | Green |
| --- | --- | --- | --- | --- |
| P2 change history walks every edit per scroll | `commands/change_history.rs:192` `history` walks the edits since the origin and since the save once and keeps the document's modified and saved rows (`History` :55) in the editor's `PaintedMargin`, kept per text, origin and save (`at_save`, the save version behind a closure as `clock::Global` cannot be named); `paint` :248 reuses it on a scroll or resize (:306) and picks the rows on screen by binary search (`on_rows` :235) | `scrolling_recomputes_no_edit_history` :575 (3,000 lines, 500 edits): two scrolls recompute 0 times, one edit once | R1, never reused: "a scroll walks no edit, left: 1, right: 0" | ok |
| P2 a stuck mount disables Path Completion | `commands/path_completion.rs:109` `Lookups`: the newest lookup's start (executor clock) and end flag, and the threads alive; a request is refused while the newest has run under `STUCK_AFTER` (2 s, :31) or `MAX_THREADS` (4, :34) live (:319) | `a_stuck_lookup_stops_blocking_path_completion_after_two_seconds` :902: a held lookup, a refused request, 2 s later a listing of another folder; then 4 held threads refuse a fifth | R2, stuck for ever: "past 2 s, another lookup starts, left: 1, right: 2"; R2cap, no cap: "4 stuck threads start no fifth, left: 6, right: 5" | ok |
| P2 a fold inside a long line | `links.rs:192` each display row's pieces between placeholders (`highlight::visible_segments` :1351), each within the screen's width of where it starts or ends, padded 2 KiB and merged; never the range between the two ends | `a_fold_inside_a_long_line_scans_only_its_shown_ends` :1508 (1 MB line, middle folded): 4,234 bytes scanned, both ends' links marked, the hidden one not | R3, the two ends' span: "scanned 1000084 bytes of a 1 MB line folded to 120" | ok |
| P2 every run re-anchored on publish | not fixable without `vendor/zed`: the display takes the whole set (`display_map.rs:1258`, `set_lexer_wrap_styles`); the pass is counted (`MixedWork.anchored`, `highlight.rs:1532`) and recorded in STYLE-PAINT-3 | `mixed_font_edit_rebuilds_only_edited_rows` :3831 asserts `anchored` equals the cached runs (2,500 per edit, one publication) | R4, uncounted: "left: Some(0), right: Some(2500)" | residual |
| P3 rows between placeholders | `highlight.rs:1311` `shown_rows`: a display row whose ends lie on different rows shows the rows of the text between its placeholders (`visible_segments`), or its start row when none shows | `shown_rows_are_the_rows_between_fold_placeholders` :3622 | R5, endpoints: "row 3 shows between two folds, left: [0..=0, 6..=6]"; R5eof, an empty end piece: "row 10 is hidden through the end, left: [8..=8, 10..=10]" | ok |
| P3 a menu changed during the lookup | `path_completion.rs:136` `menu_shown` (Zed's `CompletionsMenu::id`); a watch on the editor (:361) flags any change while the lookup runs, and the answer needs the same id | lookup test :720, step 3 (:827): a menu opened; opened and closed; dismissed and opened again | R6, round 2's guard: "a menu opened and closed meanwhile drops the answer, left: Some(2), right: None"; R6reopen: "a menu opened again meanwhile keeps the answer out, left: Some(2), right: Some(1)" | ok |
| P3 the UI timeout tested through the thread's clock | `thread_limit` :96 sets the thread's deadline apart from the request's wait (`listing_limit`); the probe counts requests done waiting (`Probe.settled`) | lookup test step 5 (:876): the thread held with a 60 s deadline, the clock advanced 250 ms, the request has stopped waiting | R7, no UI timer: "the request no longer waits, left: 8, right: 9" | ok |

Item 4 measure (unoptimised test build; an optimised one would take a cold thin-LTO build, not
run): 1,300,000 bytes of C++ with one style's size changed, 500,000 runs; per one-token edit,
anchoring 6.0-6.5 s and `set_lexer_wrap_styles` 1.3-2.3 s (four edits; a temporary test, since
removed).

Complexity (`cccc --no-cache --min 0`, with closures): `history` 16, `shown_rows` 10,
`visible_segments` 6, `links::mark` 70, `path_completion::show` 14, `change_history::paint` 8,
`edited_rows` 3, `on_rows` 1, `menu_shown` 2.

Round 3 follow-up (the Codex review of round 3; tests only, sets R8 and R9 in the same script,
`git diff -- crates` hashed the same before and after, 0d1bfb5a):

| Finding | Test | Red (mutation) | Green |
| --- | --- | --- | --- |
| P3 timed-out workers keep their slots | `a_stuck_lookup_stops_blocking_path_completion_after_two_seconds` :969 runs with the 250 ms UI wait (`LISTING_LIMIT`); each held lookup's request stops waiting (`Probe.settled`, :1004) with its gate closed, and 4 of them refuse a fifth (:1039) | R8, the slot freed when the UI stops waiting: "4 stuck threads, no longer waited for, start no fifth, left: 6, right: 5" | ok |
| P3 a menu replaced without a dismiss | lookup test :720, step 3 (:878): with the word `al` and incomplete menus, a shown menu replaced at the same caret while the lookup is held, through `show_completions`, and then one whose id changes at once, as Zed's snippet choices swap menus (`editor.rs:5008`); both keep the answer out | R9, no menu id (only the visibility watch): "a menu swapped at once keeps the answer out, left: None, right: Some(alias)" | ok |

The replacement through `show_completions` alone stays green under R9: Zed takes the old menu
(`completions.rs:767`) and notifies while none shows (`code_context_menus.rs:659`) before it
installs the new one (:799), so the visibility watch sees it. Only a swap made at once (snippet
choices) needs the id; reaching Zed's own snippet path takes the `snippet` crate, so the test
changes the shown menu's id in place.

Before the swap case asserted that the menu shows when the request is made, one of the first
full-set runs failed there ("a menu swapped at once keeps the answer out, left: None"), which is
what an answer let through looks like. That needs the menu to have been hidden at the request,
and the cause is not known. With the assertion in place, 92 further runs passed: 16 full-set
runs, 60 runs of the test alone, four copies at a time, and 16 full-set runs, two processes at a
time.

Residuals after round 3:

- Every mixed-font refresh anchors every run again and hands Zed the whole set (measured above);
  a ranged update needs a `vendor/zed` change.
- The mixed-font refresh still reads and compares every style byte (round 2's measure).
- `highlight.rs` `painted_range` spans the rows a fold hides (lexer paint was not in the finding).
- An edit, a save or Clear Change History walks every edit since the origin and the save, once
  per editor showing the document: after a bulk edit, each keystroke walks the off-screen history
  once per editor (the Codex round 3 P2, accepted; 0.5.0 walked it on every paint). The follow-up
  is an incremental row cache that updates the kept runs from the edit alone.
- A dock or panel resize without a window resize waits for the next notify.
- A refused path request shows nothing; a lookup thread stuck in the file system lives until the
  call returns (at most 4).
- `Lookups.latest` keeps one entry per editor ever used.
- On a line over 64 KiB, a URL longer than the 2 KiB margin loses its underline once its scheme
  scrolls out of the scanned window (release integration review, 2026-11-29, P3, accepted).
  Notepad++ scans the whole visible line (`Notepad_plus.cpp:3716-3718`); the window is Tessera's
  bound on that scan, and a wider margin only moves the edge.

Commands (pinned toolchain 1.98.1, kache bypassed, `CARGO_TARGET_DIR` on the internal disk):

- `cargo test -p tessera -- highlight links smart_highlight change_history edge marks print path_completion`:
  112 passed, 0 failed, 1 ignored, and 1 passed in the second binary.
- `cargo test -p npp_core`: 637 passed, 0 failed (25 binaries).
- `cargo clippy -p npp_core -p tessera --all-targets -- -D warnings`: clean.
- `cargo fmt --all -- --check`: clean.

Perf passes to move in `tools/perf/lag.py`: large-type covers the mixed-font highlight refresh and
link marking per edit; large-scroll covers smart highlight, edge, change history and link marking
per scroll.
