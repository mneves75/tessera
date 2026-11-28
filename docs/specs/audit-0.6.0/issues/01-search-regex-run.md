# 01 — Search, regex and Run

Status: open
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
