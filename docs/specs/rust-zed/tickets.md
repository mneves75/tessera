# Rust on Zed — M0 tickets

Each ticket names its owner seat, the files it owns, and its acceptance check. The main session
reviews every ticket it did not build; a ticket the main session built is reviewed by another
model (AGENTS.md: the model that built a change never reviews it).

## T1 — Cargo workspace and pins (main session) — done

Owns `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo/config.toml`, `crates/*/Cargo.toml`.
Check: `rustup run 1.98.1 cargo metadata` resolves; the pure crates test in seconds without Zed.

## T2 — `safe_save`: the atomic, bound save writer (worker: Opus 5.5, medium)

Owns `crates/safe_save/`. Port of the archived `DocumentIO.writeAtomically` and `FileBinding`
(`archive/swift/Sources/EditorKit/DocumentIO.swift`) and its tests
(`archive/swift/Tests/EditorKitTests/SaveBindingTests.swift`, the save cases of
`EncodingTests.swift`), to ENC-SAVE-1 and hardening K1–K10.
Check: `cargo test -p safe_save` and `cargo clippy -p safe_save --all-targets -- -D warnings`,
each ported test naming the K item or ENC-SAVE-1 step it proves.

## T3 — `pi_rpc`: pi's RPC mode as a Rust client (worker: Opus 5.5, medium)

Owns `crates/pi_rpc/`. Spawn `pi --mode rpc` with ADR 0012's flags, write commands as JSONL, read
events on a thread, answer dialog `extension_ui_request`s with a cancellation, abort, shut down.
Check: `cargo test -p pi_rpc` against a stand-in executable, no network.

## T4 — Menu table generator (main session)

Owns `tools/gen_menu.py`, `crates/tessera/src/menu_table.rs` (generated),
`docs/spec/command-coverage.md` (generated). Reads `.scratch/upstream/npp/PowerEditor/src/Notepad_plus.rc`
and `menuCmdID.h` at v8.9.9. Check: `tools/gen_menu.py --check` exits 0 on a clean tree and 1
after a hand edit of the generated file.

## T5 — The app crate (main session)

Owns `crates/tessera/`. Zed bootstrap (ADR 0011), `TesseraFs` (save and write through
`safe_save`, everything else delegated to `RealFs`), menu bar from the table with M0 handlers,
default settings, `--printenv` handling, the AI panel on `pi_rpc`.
Check: `cargo test -p tessera` (unit tests for `TesseraFs` and the menu wiring) and the live
acceptance in `spec.md`.

## T6 — Scripts and docs (main session)

Owns `init.sh`, `build.sh`, `AGENTS.md`, `README.md`, `CHANGELOG.md`, `docs/spec/01-architecture.md`,
`15-roadmap.md`, `16-upstream-tracking.md`, `docs/agents/`. Check: `./init.sh` green; links in the
changed docs resolve.
