# T1 — Cargo workspace and pins

Status: resolved
Type: task
Owner: main session

Owns `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo/config.toml`, `crates/*/Cargo.toml`.
Check: `rustup run 1.98.1 cargo metadata` resolves; the pure crates test in seconds without Zed.
