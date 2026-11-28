# 02 — Plugins and Lexilla

Status: open
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`lexilla:LexFortran.cxx:GetContinuedPos:unbounded-past-end-scan`,
`plugin_rpc:client:profile-usr-subpath-includes-usr-local`, plus the wave-2 plugin records that
validation keeps (`plugin_rpc/folder:open_no_follow:fifo-open-blocks-import-on-ui-thread`,
`plugin_rpc/client:reply-bytes-unbounded-retained-while-writer-blocked`,
`tessera/plugins:host_call:no-rate-or-cost-budget-ui-thread-saturation`). The spec table gains
their rows before this ticket starts them.

Files owned: `crates/lexilla/**`, `crates/plugin_rpc/**`, `crates/tessera/src/plugins.rs`,
ADR 0020, the plugins and languages chapters, and ledger rows for `LexFortran.cxx`.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- The LexFortran cases from the v2-07 plan (`forall (i) &\n`, `forall (i) &!x`, `where (a) &\n`)
  finish under a timeout and were red (timed out) before the patch. The controls and
  `upstream_examples_match_styled` still pass.
- `rustup run 1.98.1 cargo test -p lexilla -p plugin_rpc` passes, as does
  `cargo test -p tessera plugins`.
- `cargo clippy -p lexilla -p plugin_rpc -p tessera --all-targets -- -D warnings` is clean.
