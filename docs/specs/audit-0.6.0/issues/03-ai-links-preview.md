# 03 — AI panel, links and previews

Status: open
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`crates/tessera/src/ai_panel.rs:proposal-diff-shows-format-characters-unencoded`,
`tessera/agent:open_documents:full-text-copy-per-call-and-render`,
`faw:context-menu-markdown-svg-preview-bypasses-link-gate-and-read-bounds`,
`tessera/links/refused-predicate-mode-bits-and-extension-only`, plus the wave-2 record
`tessera/links:mark:whole-buffer-line-utf16-offset-table-per-scroll` if validation keeps it.

Files owned: `crates/tessera/src/{ai_panel.rs,agent.rs,links.rs,panels/folder_workspace.rs,cli_server.rs}`,
the links (CFG-DEV-8) and AI chapters, and ADR 0021.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- Added tests were red before the change: `proposal_snippet` with U+3164, U+2800, U+034F and
  U+00A0; a Finder alias whose original is a `.command` file. The alias test sets the
  `com.apple.FinderInfo` alias flag, or creates the alias with `NSURL` bookmark APIs. It never
  runs Finder or `osascript`.
- The FAW context-menu test asserts that Markdown Preview and SVG Preview are absent.
- `rustup run 1.98.1 cargo test -p tessera` passes for `ai_panel`, `agent`, `links`,
  `folder_workspace` and `cli_server`. `cargo clippy -p tessera --all-targets -- -D warnings` is
  clean.
