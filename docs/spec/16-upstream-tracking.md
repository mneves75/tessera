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
2. Move every Zed line in `Cargo.toml` to the new tag in one change, and every GPUI line to the
   `zed-industries/gpui` revision in that tag's root manifest, never to GPUI's `main`: two copies
   of a GPUI type do not unify. Then run `rustup run <toolchain> cargo update -p gpui -p editor`
   (one crate of each repository updates its whole git source).
3. Move the source pins in `tools/vendor_zed.py`, port each `vendor/zed/<crate>.patch`, and run
   `python3 -I tools/vendor_zed.py --check`. Re-check the citations in `portability-ledger.csv`.
4. Re-run ADR 0011's checks on the new build: `./init.sh`, a launch with `TESSERA_DATA_DIR`, the
   40-second socket sample, the save round trip, and the window close and quit prompts.
5. Record the new numbers in ADR 0011 and the tag in `00-overview.md`.

### Beta 12 dependency decisions

Zed is at [v1.33.0](https://github.com/zed-industries/zed/releases/tag/v1.33.0), commit
`3b41dc26161f439597e42a189131869c46775d8c`. That release moved GPUI and its helper crates to
`zed-industries/gpui`; the root manifest names revision `72729192efec27c9f1072f5fba3c272dc38ee2fa`,
and so does Tessera's. `Cargo.lock` holds 104 crates from the first repository and 17 from the
second, beside ten vendored ones.

Every other crate is at the newest release its dependents accept. These holds were tested again:

- `rust-embed*` stays at 8.11.0 and `yawc` at 0.4.3, for the reasons under beta 6.
- `agent-client-protocol` moved to 5.7.0 with Zed's own constraint.
- `blocking` stays on the fixed commit below: no newer version is published.
- Rust stays at 1.100.0, Zed's toolchain.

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

- Zed v1.33.0 takes GPUI from this repository, at a revision of 2026-12-09. Tessera follows that
  revision; GPUI's `main` moves its API ahead of Zed's.
- `limit-decoded-image-size` (`gpui#291`) is in `vendor/zed/gpui.patch` (`img.rs`, `platform.rs`)
  against oversized still, GIF and animated WebP allocations.
- Merged after that revision, so they arrive with a later Zed tag: `gpui#310` (`Scene::replay`
  without redundant clones), `gpui#513`, `gpui#519`, `gpui#648` and `gpui#810`.

## Notepad++ `v8.9.9.1` & Nextpad++ `v1.1.4` Parity (`1.0.0-beta.5`)

- `external_change::reload`: manual `Edit > Read-Only` (`Capability::Read`) is preserved across external reloads of writable files, while disk `0o444 <-> 0o644` changes still update via `apply()`.
- `Commands::close`: closing an inactive clean tab keeps the active tab focused.
- `ResultsPanel`: inherits `ThemeSettings::buffer_font` through Zed `Editor::multi_line`.
- `FolderPanel` FAW symlinks (`isFawSymlinkAllowed`): covered by `folder_workspace::tests::faw_symlink_setting`.
- `lao.xml` CLI mapping (`-L lo` / `lo-la`): deferred until upstream `lao.xml` localization is bundled in `crates/tessera/localization/`.
