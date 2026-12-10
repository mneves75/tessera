# 16 — Tracking upstream releases

## Notepad++

1. Clone the new tag into `.scratch/upstream/npp-<tag>`; record its commit.
2. Diff it against the pinned tag for: `Notepad_plus.rc` and `menuCmdID.h` (regenerate the menu
   table with `tools/gen_menu.py --npp <clone>`), every file cited in `portability-ledger.csv`,
   `Parameters.cpp` (formats and defaults), `langs.model.xml`, `stylers.model.xml`, shipped themes,
   UDLs, functionList and API files.
3. Update the spec rows whose sources moved, in the same change.
4. Re-run the oracle on the new reference build; keep the old goldens, add the new ones beside them.
5. Bump the baseline in `00-overview.md` only when all of the above pass.

## Zed

1. Read the new tag's `Cargo.toml` and `rust-toolchain.toml`: copy its `[patch.crates-io]` entries
   that are in Tessera's graph and its toolchain into Tessera's root files.
2. Move every Zed line in `Cargo.toml` to the new tag in one change and run
   `rustup run <toolchain> cargo update -p gpui` (any Zed crate updates the whole git source).
3. Re-run ADR 0011's checks on the new build: `./init.sh`, a launch with `TESSERA_DATA_DIR`, the
   40-second socket sample, the save round trip, and the window close and quit prompts.
4. Record the new numbers in ADR 0011 and the tag in `00-overview.md`.

## Standalone GPUI (`zed-industries/gpui`)

- `zed-industries/gpui` (`v0.3.0`) cannot replace Zed's in-tree `crates/gpui` directly while
  `editor`, `workspace`, `project`, and `ui` depend on Zed's workspace `gpui` types (`Entity`,
  `Window`, `App`, `View` type-unification).
- Upstream `zed-industries/gpui` branches audited at `1.0.0-beta.5`:
  - `limit-decoded-image-size` (`gpui#291`): backported into `vendor/zed/gpui.patch` (`img.rs`,
    `platform.rs`) for defense-in-depth against oversized still/GIF/animated WebP allocations.
  - `gpui-scene-replay-fast-path`, `gpui-text-paint-line-hoist`,
    `gpui-text-merge-runs-at-spaces`: tracked for future Zed tags or targeted Hillclimb
    backports once `v1.33.0` lands.

## Notepad++ `v8.9.9.1` & Nextpad++ `v1.1.4` Parity (`1.0.0-beta.5`)

- `external_change::reload`: manual `Edit > Read-Only` (`Capability::Read`) is preserved across external reloads of writable files, while disk `0o444 <-> 0o644` changes still update via `apply()`.
- `FindWindow`: Find/Replace tab supports `Highlight all matches` (`findDlgHighlightMatches` behavior) on `HighlightKey::HighlightsTreeView(LAYERS + 5)`, clearing on toggle-off or dialog close without altering the v8.9.9 309-field `config.xml` contract.
- `ResultsPanel`: inherits `ThemeSettings::buffer_font` through Zed `Editor::multi_line`.
- `FolderPanel` FAW symlinks (`isFawSymlinkAllowed`): covered by `folder_workspace::tests::faw_symlink_setting`.
- `lao.xml` CLI mapping (`-L lo` / `lo-la`): deferred until upstream `lao.xml` localization is bundled in `crates/tessera/localization/`.
