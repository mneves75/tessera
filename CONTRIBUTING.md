# Contributing to Tessera & Agents Notes

Thank you for your interest in contributing to **Tessera** (macOS Notepad++-compatible editor) and **Agents Notes** (macOS & Linux Markdown notes app). Both apps live in this GPL-3.0-or-later Rust workspace.

## Prerequisites

- **Rust:** pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.0` via `rustup`, with `rustfmt` and `clippy`).
- **Python:** 3.11+ (used by verification and table-generation scripts under `tools/`).
- **macOS (Tessera & Agents Notes):** full **Xcode 26+** with the **Metal Toolchain** component (`xcodebuild -downloadComponent MetalToolchain`) for Liquid Glass `.icon` and shader builds, plus **CMake**.
- **Linux (Agents Notes):** Wayland/X11 and Vulkan development headers, plus `bubblewrap` (`bwrap`) for agent sandboxing.

## Building & Testing

Cargo must run with the pinned toolchain first on `PATH` (Homebrew's `cargo` ignores `rust-toolchain.toml`):

```bash
export RUSTC="$(rustup which --toolchain 1.100.0 rustc)"
export PATH="$(dirname "$RUSTC"):$PATH"

# Fast pure-Rust crates (seconds)
rustup run 1.100.0 cargo test --locked -p safe_save -p pi_rpc -p npp_core -p run_workspace -p notes_core

# Full macOS verification suite
./init.sh

# Release verification (app bundle + TLA+ formal models + offline RustSec scan)
./init.sh --app --formal --advisories

# Linux / cross-platform Agents Notes checks
rustup run 1.100.0 cargo test --locked \
  -p agentnotes -p tessera_features -p safe_save -p npp_core -p npp_regex \
  -p run_workspace -p notes_core -p agent_panel
```

## Architecture & Rules

1. **Pure crates stay decoupled:** `npp_core`, `safe_save`, `pi_rpc`, `plugin_rpc`, `run_workspace`, `notes_core`, and `shortcuts_text` never depend on Zed or GPUI.
2. **Zed is pinned, never edited ad hoc:** all Zed git dependencies pin one tag (`v1.31.0` in `Cargo.toml`). Any patch to a Zed crate lives in `vendor/zed/<crate>.patch`, is recorded in [`docs/spec/portability-ledger.csv`](docs/spec/portability-ledger.csv), and is regenerated and verified via:
   ```bash
   python3 -I tools/vendor_zed.py --check
   ```
3. **Every document/note byte saves through `safe_save`:** see [ADR 0018](docs/adr/0018-vendored-project-save-identity.md) and [`docs/SECURITY.md`](docs/SECURITY.md).
4. **Local-only by default:** no background network calls are allowed unless explicitly initiated by the user.
5. **Lint hygiene:** workspace lints deny `unwrap_used`, `dbg_macro`, `todo`, `unsafe_op_in_unsafe_fn`, and `undocumented_unsafe_blocks`. Run `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings`.
6. **Notepad++ & MiaoYan citations:** behaviors matching Notepad++ cite `path:line` at tag `v8.9.9` in [`docs/spec/`](docs/spec/); Agents Notes behaviors matching MiaoYan cite `tw93/MiaoYan` `V4.12.0` in [`docs/specs/agentnotes/`](docs/specs/agentnotes/).

## Pull Requests

- Use [Conventional Commits](https://www.conventionalcommits.org/) (e.g., `fix(safe_save): ...`, `feat(agentnotes): ...`, `docs: ...`).
- Keep PRs focused and include tests that fail without your change for bug fixes and security-boundary changes.
- Never commit secrets, personal notes/vaults, or machine-specific paths.
- By contributing, you agree that your contributions will be licensed under the [GPL-3.0-or-later](LICENSE) license.

## Security

Do not open public issues for security vulnerabilities. Follow [`SECURITY.md`](SECURITY.md).
