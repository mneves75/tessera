# Cheap hardening

Status: resolved
Type: security fix
Owner: executor

Small changes the audit's hunters noted. Each is independent; skip any that turns out not to be
small and say why.

1. `crates/tessera_cli/src/main.rs` (and wherever the CLI prints a reply or a path) prints the
   app's error text and file names raw to the terminal: escape control characters (C0, DEL, C1,
   and ESC sequences) before printing, as `\x1b`-style text.
2. `crates/tessera/src/user_shortcuts.rs` (around :357) compares HMAC hex with `==`: use the
   `hmac` crate's `verify_slice` (or an existing constant-time compare already in the tree).
3. `crates/tessera/src/fs.rs` `copy_file` reads its source with `std::fs::read`: read through the
   bounded no-follow reader the rest of the door uses.
4. `apple/QuickLook/SessionPreview.swift` `decodeXmlEntities` (:155-197) rescans the string for
   each entity (quadratic) and decodes values libxml2 already decoded: make it one pass, or delete
   it if libxml2 always delivers decoded values for the callback used (check the libxml2 API the
   file uses). Build it with the project's existing Apple build path if the sandbox allows;
   otherwise leave it and say so.

## Answer

1. Escaped CLI diagnostics and list names via `escape_list_name` and interactive terminal `text` output via `escape_terminal_text` (preserving `\n`/`\t` while escaping C0/DEL/C1/bidi/format controls) in `crates/tessera_cli/src/{lib,main}.rs`; added `crates/tessera_cli/tests/terminal_output.rs`.
2. Switched `crates/tessera/src/user_shortcuts.rs` HMAC comparison to constant-time `subtle::ConstantTimeEq::ct_eq`.
3. Routed `crates/tessera/src/fs.rs::copy_file` source reads through `read_bound_at_most(&source, FILE_SIZE_MAX)`.
4. Replaced quadratic entity replacement in `apple/QuickLook/SessionPreview.swift::decodeXmlEntities` with a single-pass UTF-8 byte scan (no double-decoding).
Updated ADR 0018 and `docs/spec/{02-formats/shortcuts.md,12-macos-integration.md}`.

Verified on host:
- `cargo test --locked --offline -p tessera_cli` (40/40 passed, including `command_errors_escape_terminal_controls`)
- `cargo test --locked --offline -p tessera -- user_shortcuts::` (passed)
- `tools/apple_tests.sh` (14/14 passed)
- `cargo clippy --locked --offline -p tessera_cli -p tessera --all-targets -- -D warnings` passed
