# T3 — `pi_rpc`: pi's RPC mode as a Rust client

Status: resolved
Type: task
Owner: worker: Opus 5.5, medium

Owns `crates/pi_rpc/`. Spawn `pi --mode rpc` with ADR 0012's flags, write commands as JSONL, read
events on a thread, answer dialog `extension_ui_request`s with a cancellation, abort, shut down.
Check: `cargo test -p pi_rpc` against a stand-in executable, no network.
