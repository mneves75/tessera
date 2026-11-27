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
