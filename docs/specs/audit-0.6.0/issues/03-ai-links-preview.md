# 03 — AI panel, links and previews

Status: open
Type: security
Owner: Opus 5.5 executor; review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`crates/tessera/src/ai_panel.rs:proposal-diff-shows-format-characters-unencoded`,
`tessera/agent:open_documents:full-text-copy-per-call-and-render`,
`faw:context-menu-markdown-svg-preview-bypasses-link-gate-and-read-bounds`,
`tessera/links/refused-predicate-mode-bits-and-extension-only`,
`zed-editor/hover_links:find_file:cmd-hover-abs-path-stat-ungated-by-NoUrlFinder`,
`tessera/keymap:internal-commands-remap-ungated-binds-open-default-viewer-on-active-document`.

Files owned: `crates/tessera/src/{ai_panel.rs,agent.rs,links.rs,panels/folder_workspace.rs,cli_server.rs}`
(link marking in `links.rs` belongs to ticket 05), the `IDM_FILE_OPEN_DEFAULT_VIEWER` arm of
`commands/file.rs`, `vendor/zed/editor` with its ledger row, the
links (CFG-DEV-8) and AI chapters, and ADR 0021.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- Added tests were red before the change: `proposal_snippet` with U+3164, U+2800, U+034F and
  U+00A0; a Finder alias whose original is a `.command` file. The alias test sets the
  `com.apple.FinderInfo` alias flag, or creates the alias with `NSURL` bookmark APIs. It never
  runs Finder or `osascript`.
- Open in Default Viewer on a `.command` document, an executable file and an `.app` bundle path
  opens nothing (`cx.opened_url()`/the test platform's opened paths stay empty) and shows the
  links' refusal; on a `.txt` document it still opens. Red first for the `.command` case.
- The FAW context-menu test asserts that Markdown Preview and SVG Preview are absent.
- Cmd-hover over `/etc/hosts` in a test editor runs no file lookup: the vendored `hover_links`
  path returns before `find_file` (a test in the vendored crate or a counting `Fs`), red first.
- `rustup run 1.98.1 cargo test -p tessera` passes for `ai_panel`, `agent`, `links`,
  `folder_workspace` and `cli_server`. `cargo clippy -p tessera --all-targets -- -D warnings` is
  clean.
