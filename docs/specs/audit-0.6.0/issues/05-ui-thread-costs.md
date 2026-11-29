# 05 — Repaint, print and path-completion costs on the UI thread

Status: open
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
