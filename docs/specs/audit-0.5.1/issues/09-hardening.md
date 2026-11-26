# Cheap hardening

Status: open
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
