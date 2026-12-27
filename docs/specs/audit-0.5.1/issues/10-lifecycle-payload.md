# Snapshot payload of a document closed with No is retired

Status: resolved
Type: security fix
Owner: main session

In snapshot mode, a dirty document closed with No keeps its backup payload on disk, and
`session.xml` still names it. Owner: the main session (lifecycle rules in AGENTS.md: failing test
first, lifecycle-formal-verify before and after).

## Answer

Added `lifecycle::tab_closed` (invoked from `pane::Event::RemovedItem` in `crates/tessera/src/main.rs`) and retired payloads for buffers no longer open in any pane inside `take_snapshot` as `Retired::Clean`, triggering `session.xml` publication and post-publication payload unlinking. Added failing-first GPUI test `closed_with_no_retires_its_payload`, updated `docs/spec/02-formats/session.md`, and updated the formal model in `tools/verify_lifecycle_model.py`.

Verified on host:
- `python3 -I tools/verify_lifecycle_model.py --check` (Z3 11/11 UNSAT, BFS 0 violations across 3429 states, 6/6 negative controls caught)
- `cargo test --locked --offline -p tessera -- lifecycle:: commands::close rescue::` (75/75 passed)
- `cargo clippy --locked --offline -p tessera --all-targets -- -D warnings` passed
