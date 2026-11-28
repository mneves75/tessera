# 04 — Settings, Fs and build

Status: open
Type: security
Owner: Opus 5.5 executor (settings and Fs); main session (build.sh); review by another model

Records (full text in `security-audit/run-2/findings.json`, by fingerprint):
`tessera/preferences/tab_settings-unclamped-config-TabSetting-size-soft-indent-repeat`,
`zed-buffer-settings/ensure_final_newline_on_save/modeline+editorconfig-outside-tessera-layers`,
`tessera-fs:load-passthrough-unbounded-worktree-config-reads`,
`build.sh:build-root-writer-unchecked-before-sign`, plus the wave-2 record
`zed-language-settings/tab_size/modeline+editorconfig-unclamped-editor-indent-spaces` if
validation keeps it.

Files owned: `crates/tessera/src/{preferences.rs,fs.rs,main.rs}` (the `TESSERA_SETTINGS`
block only), `vendor/zed/language/**` with its `.patch` file, `build.sh`, `tools/build_apple.sh`,
the ledger rows for those patches, the preferences chapter, and ADR 0018.

## Done when

- Each decision in `../spec.md` for these records is implemented.
- Added tests were red before the change:
  - the tab-width clamp at each entry point;
  - the v2-16 plan's cases A and B (modeline and `.editorconfig`), whose saved bytes stay without
    a final newline;
  - `TesseraFs::load` on a FIFO and on an oversized file, each returning an error within a
    second.
- `zsh -n build.sh` passes, and `./build.sh --debug` builds into a fresh build root.
- `rustup run 1.98.1 cargo test -p tessera` passes for `preferences`, `fs`, `documents` and
  `main`. `cargo clippy -p tessera --all-targets -- -D warnings` is clean.
