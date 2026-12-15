# Highlight Patterns: one budget per repaint

Status: resolved
Type: security fix
Owner: executor

`crates/tessera/src/tessera_tools.rs` `repaint_editor_overlays` (around :618-666) runs every
Highlight Patterns regex over the visible text on the UI thread at each repaint. Each pattern
stops at 4096 matches, but empty matches are not counted and there is no limit across patterns,
so a document plus a few patterns stall typing.

Decision: one budget per repaint shared by all patterns: at most 4096 matches in total, empty
matches counted, and an empty match advances the scan by one character (not one byte; this also
closes the M7 zero-width follow-up). Stop scanning when the budget is spent and keep the
highlights found so far. If the engine used here can backtrack (check whether it is `npp_regex`,
Boost, or Rust `regex`), also stop at a wall-clock deadline of 8 ms per repaint, checked between
matches. Test: a pattern that matches empty everywhere and several patterns together stay within
the budget (the scan contains a regex, so a test is required).

## Answer

Added a shared 4096-match and 8 ms wall-clock budget per repaint in `crates/tessera/src/tessera_tools.rs::highlight_matches`, counting empty matches, advancing by one UTF-8 character with explicit UTF-8 boundary and forward-progress guards, and keeping highlights already found. Updated `docs/specs/bbedit-features/spec.md`.

Verified on host:
- `cargo test --locked --offline -p tessera -- tessera_tools::` (passed, including `highlight_rules_share_a_budget_and_count_empty_unicode_matches`)
- `cargo clippy --locked --offline -p tessera --all-targets -- -D warnings` passed
