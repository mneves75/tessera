# T5 — The app crate

Status: open
Type: task
Owner: main session

Owns `crates/tessera/`. Zed bootstrap (ADR 0011), `TesseraFs` (save and write through
`safe_save`, everything else delegated to `RealFs`), menu bar from the table with M0 handlers,
default settings, `--printenv` handling, the AI panel on `pi_rpc`.
Check: `cargo test -p tessera` (unit tests for `TesseraFs` and the menu wiring) and the live
acceptance in `spec.md`.
