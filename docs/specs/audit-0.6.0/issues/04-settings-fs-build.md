# 04 — Settings, Fs and build

Status: done (2026-11-29)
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

## Result (2026-11-29)

Branch `fix/a060-04`, merged with `feat/v0.6.0` at `0e0525c6` (no conflicts). The build.sh record
(`build.sh:build-root-writer-unchecked-before-sign`) landed earlier on `feat/v0.6.0` as
`63ad8119`/`11be8085`; nothing here touches `build.sh`.

Records:

- `tessera/preferences/tab_settings-unclamped-config-TabSetting-size-soft-indent-repeat`:
  `crates/tessera/src/preferences.rs:331-356` (`MAX_TAB_WIDTH`, `tab_settings`). config.xml
  `TabSetting` is parsed as `i64` and clamped to 1…256. A width of 0 or below stays at
  Notepad++'s 4 (`Parameters.cpp:6428-6430`, `ScintillaEditView.cpp:4447`), as before, rather
  than the 1 in the spec text, because Notepad++ draws 4 there. A langs.xml `tabSettings` passes
  through the same clamp. The `tab_size` written to Zed (`zed_settings`, default and every mapped
  language) comes from `tab_settings`. Rule in `docs/spec/08-preferences.md:17-22`.
- `zed-buffer-settings/ensure_final_newline_on_save/modeline+editorconfig-outside-tessera-layers`:
  `preferences.rs:398-400` sets `modeline_lines: 0` in Tessera's *user* settings. Zed reads it
  only from user or default settings (`lsp_store.rs:5623-5626`), so the `TESSERA_SETTINGS` line the
  first worker added (a global setting, which Zed ignores here) was dropped. `.editorconfig`:
  `vendor/zed/language/src/language_settings.rs:774-792` (regenerated `vendor/zed/language.patch`,
  ledger row `docs/spec/portability-ledger.csv:123`). **Deviation from the spec's decision:**
  `merge_with_editorconfig` drops final-newline, trailing-whitespace, end-of-line and
  max-line-length rules, but keeps `indent_size`/`tab_width` (clamped to 256) and `indent_style`.
  Applying nothing would silently disable the shipped opt-in `honorEditorConfigIndent`
  (MAC-ERG-1, `docs/specs/bbedit-features/spec.md:128`): `tessera_tools.rs:567-575` feeds its
  synthesized indent-only rules through the same `LocalSettingsKind::Editorconfig` store. The
  residual: a real `.editorconfig` in a visible worktree can still set indentation (never saved
  bytes) with that preference off, as in 0.5.0. Closing that needs a change outside this
  ticket's files (`tessera_tools.rs` or vendored `project`). Chapter 08 records it
  (`08-preferences.md:23-27`).
- wave-2 `zed-language-settings/tab_size/modeline+editorconfig-unclamped-editor-indent-spaces`
  (not in the decision table): covered by the above (no modeline is read; an `.editorconfig`
  width is clamped to 256).
- `tessera-fs:load-passthrough-unbounded-worktree-config-reads`: `crates/tessera/src/fs.rs:57`,
  `:951-957`, `:1687-1698`. `TesseraFs::load` reads through `read_bound_at_most`, the reader
  `load_bytes` uses (`O_NONBLOCK`, regular files only), capped at `MAX_FILE_BYTES` (64 MiB), on
  Zed's background executor as `RealFs::load` does (`crates/fs/src/fs.rs:962-970` at v1.28.1),
  then decodes UTF-8. A link is followed, as Zed's read did. `TesseraFs::new` takes that
  executor; its callers (`main.rs:196-199`, `main.rs:1640`, `one_rule_checker.rs:1636`, the
  `fs` tests) pass the one they hand `RealFs`. The first worker's no-follow variant was dropped:
  it refused symlinked settings files, a behaviour change the decision did not ask for. ADR 0018
  records it (`docs/adr/0018-vendored-project-save-identity.md:37-43`).

Review (Codex, `84fdd2b9..6b950fec`), both findings decided by the main session:

- P2 accepted, `fs.rs` `load` read synchronously on the UI thread (Zed's settings observer
  awaits it in a foreground task). Fixed above. Why the earlier `smol::unblock` attempt failed
  `documents::interleave_tests::save_as_that_never_writes_leaves_nothing` (3/3 alone,
  `waiting_claims()` 1, want 0): a test-only print showed the claim left was B's Save As onto
  `locked/x.txt`, whose bytes had landed but whose Zed save task had not finished. With a wait
  loop added it released after 12 more `run_until_parked` + 100 ms rounds (1.35 s): each `load`
  the task awaits ran on a smol thread, which GPUI's test dispatcher does not drive, so each one
  cost a whole round of `settle_answering`'s five. The test was right to expect the save to
  finish once the executor is parked; the cause was a read outside the executor. On the
  background executor the dispatcher runs the read, and the test passes unchanged.
- P2 rejected, a project `.zed/settings.json` raising `tab_size` past 256: no folder is
  trusted (`crates/tessera/src/main.rs:834-843`, `trusted_worktrees::init(Default::default())`),
  so project settings never apply.

Tests (cognitive complexity: `tab_settings` 2, `TesseraFs::load` 0, `merge_with_editorconfig` 0,
`zed_settings` 17; the tests are required by this ticket's Done-when and the review):

| Test | Red on unfixed code (fix hunks reverted, tests kept) | Green |
|---|---|---|
| `preferences::tests::tab_width_is_clamped_at_every_entry_point` | FAILED: `TabSetting size 2147483647` gave `2147483647`, want 256 | ok |
| `fs::tests::load_rejects_fifo_without_hanging` | FAILED: `took 1.575542291s` (blocked until the test's writer came) | ok |
| `fs::tests::load_rejects_oversized_file_and_device` | FAILED: oversized file read `Ok(67108865)` bytes | ok |
| `fs::tests::load_reads_on_the_background_executor` | FAILED on the in-place `load` (`6b950fec`'s body): "the read ran in the caller's poll" | ok |
| `documents::tests::modeline_does_not_add_final_newline_on_save` (cases control, emacs, vim) | FAILED: emacs `require-final-newline: t` saved `…abc\n`, want `…abc` | ok |
| `documents::tests::editorconfig_does_not_add_final_newline_on_save` (Case B) | FAILED: saved `Xabc\n` (trimmed, newline added), want `Xabc  ` | ok |

Red run: `tessera-7533315828b97ad8 <the five names> --test-threads=1`: 0 passed, 5 failed, 250 s;
the sixth alone, `--exact`: 0 passed, 1 failed, 0.12 s. Each
test stops at its first failing assertion, so the vim modeline case, `/dev/null` and the
`.editorconfig` tab-width clamp were not seen red on their own.

Commands on the final code, `76737501` (pinned toolchain, kache bypassed, `CARGO_TARGET_DIR`
under `~/Library/Developer/Tessera`):

- `rustup run 1.98.1 cargo test -p tessera -- preferences fs documents main`: 237 passed, 0 failed, 822 filtered out, 165.75 s.
- `rustup run 1.98.1 cargo clippy -p tessera --all-targets -- -D warnings`: exit 0.
- `rustup run 1.98.1 cargo fmt --all -- --check`: at `76737501` it reported only
  `crates/plugin_rpc/src/{client/tests.rs,folder.rs}` (ticket 02, fixed on feat in `67105411`);
  after merging `feat/v0.6.0` (`004736a0`) again, as `94a3810b` (no conflicts, none of this
  ticket's files touched), it passes.
- On `94a3810b`: `vendor_zed.py --check` and `zsh -n build.sh` pass. The four-module run was
  stopped when the internal disk fell below 15 GB free (other sessions' builds): 235 passed and
  1 failed, `fs::backup_tests::a_save_backs_up_the_file_it_replaces`, which passed 3/3 alone
  (2.6-4.1 s) and in the `76737501` run; one test was still running. Clippy was not rerun there;
  the merge changed only feat's files.
- `python3 -I tools/vendor_zed.py --check`: pass (all nine crates match, `language` plus
  `language.patch`).
- `zsh -n build.sh`: pass.
- `rustup run 1.98.1 cargo test -p language`: not run. The vendored crate has no tests on
  `merge_with_editorconfig`, and its dev-dependencies are dropped outside Zed's workspace.
