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

### Beta 6 dependency decisions

All 119 Zed sources still resolve to the [v1.32.0 release](https://github.com/zed-industries/zed/releases/tag/v1.32.0),
commit `53049128656d3c46bf910399794d78b2ae83c10e`. [The fork sync](https://github.com/mneves75/zed/pull/1)
preserved both parents in `4d67291ccc6a397884df458a608ded26aec6fe08`. Its tree equals
the release tree. Cargo continues to use the official repository.

The lock refresh changed the resolved entries for 392 dependency names. Keep the following
constraints until the Zed pin or the affected upstream API changes, then rerun the full build.

- Zed and the ACP bridge share `agent-client-protocol` 5.5.1. Updating only the bridge would
  split protocol types or conflict with Zed's exact constraint.
- `rust-embed`, `rust-embed-impl` and `rust-embed-utils` remain at 8.11.0. The newer macros
  reference `EmbeddedCompressedFile`, absent from Zed's `util::__rust_embed` re-exports.
- `yawc` stays at 0.4.3. Version 0.4.4 requires its TLS feature for `with_connector`,
  used by the pinned Zed build with default features disabled.

### Beta 11 dependency & fork verification

- Re-verified `zed-industries/zed` and `mneves75/zed`: `v1.32.0` (`53049128656d3c46bf910399794d78b2ae83c10e`) remains the latest stable Zed tag (only prerelease `v1.33.0-pre` exists), and `mneves75/zed` `main` (`4d67291ccc6a397884df458a608ded26aec6fe08`) already matches `v1.32.0`.
- Bumped declared workspace bounds for `flate2` (`1.1.11`), `pulldown-cmark` (`0.13.6`), `roxmltree` (`0.21.3`) to match resolved lockfile versions, and updated compatible lockfile entries (`indoc` `2.0.9`, `inventory` `0.3.26`, `jobserver` `0.1.36`, `unindent` `0.2.5`) while keeping `rust-embed*` at `8.11.0`, `yawc` at `0.4.3`, `agent-client-protocol*` at `5.5.1`, and `blocking` at `bbb3773a` (Cargo also resolved two pre-cached transitive edges during `indoc`/`jobserver` selection: `cssparser-macros` -> `syn 2.0.119` instead of `3.0.10`, and `tempfile` -> `getrandom 0.3.4` instead of `0.4.4`).

## Beta 7 idle worker fix

The published `blocking` 1.7.0 keeps idle workers under the pool limit alive.
Use [the upstream fix](https://github.com/smol-rs/blocking/commit/bbb3773a1ab06f867b256d13429927f9c97a4a41),
one commit after 1.7.0. Remove the Cargo patch when a published version passes
`cargo test --locked -p agent_panel --test idle_worker` and the paired idle probe.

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
- `Commands::close`: closing an inactive clean tab keeps the active tab focused.
- `ResultsPanel`: inherits `ThemeSettings::buffer_font` through Zed `Editor::multi_line`.
- `FolderPanel` FAW symlinks (`isFawSymlinkAllowed`): covered by `folder_workspace::tests::faw_symlink_setting`.
- `lao.xml` CLI mapping (`-L lo` / `lo-la`): deferred until upstream `lao.xml` localization is bundled in `crates/tessera/localization/`.
