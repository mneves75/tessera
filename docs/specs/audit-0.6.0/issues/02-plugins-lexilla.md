# 02 — Plugins and Lexilla

Status: done (2026-11-28; merged as 84fdd2b9, review findings fixed in 51b5be87, plugin group and quit follow-ups in fix/formal-plugins 14203e7d)
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`lexilla:LexFortran.cxx:GetContinuedPos:unbounded-past-end-scan`,
`plugin_rpc:client:profile-usr-subpath-includes-usr-local`,
`plugin_rpc/folder:open_no_follow:fifo-open-blocks-import-on-ui-thread`,
`plugin_rpc/folder:read_tree:path-walk-follows-swapped-subfolder-link`,
`plugin_rpc/client:reply-bytes-unbounded-retained-while-writer-blocked`,
`tessera/plugins:host_call:no-rate-or-cost-budget-ui-thread-saturation`.

Files owned: `crates/lexilla/**`, `crates/plugin_rpc/**`, `crates/tessera/src/plugins.rs`,
ADR 0020, the plugins and languages chapters, and ledger rows for `LexFortran.cxx`.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- The LexFortran cases from the v2-07 plan (`forall (i) &\n`, `forall (i) &!x`, `where (a) &\n`)
  finish under a timeout and were red (timed out) before the patch. The controls and
  `upstream_examples_match_styled` still pass.
- `plugin_rpc::folder` tests, red first: a FIFO named `plugin.toml` makes import return an error
  under a 2 s timeout; a subfolder swapped for a symlink between listing and descent is refused.
- A `plugin_rpc::client` test, red first: a peer that never reads stdin while 64 MiB of replies
  queue gets killed, and the queued bytes stay under the bound plus one reply.
- `document_call` for `getSelection` and `setSelection` copies no document text (a counter or
  allocation check in the test). A burst of 10,000 pipelined host calls never keeps the UI task
  running longer than 8 ms per turn, measured in the test with the loop's own clock.
- `rustup run 1.98.1 cargo test -p lexilla -p plugin_rpc` passes, as does
  `cargo test -p tessera plugins`.
- `cargo clippy -p lexilla -p plugin_rpc -p tessera --all-targets -- -D warnings` is clean.
