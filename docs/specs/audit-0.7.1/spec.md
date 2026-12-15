# Security audit fixes (0.7.1)

The 2026-12-01 source security audit (run 2, standard profile, source ref `8cdfa57c`, out-of-tree run
record `~/security-audit-skill/tessera/run-2/`) covered 20 units (19 covered, 1 candidate, 0
deferred), including the three units deferred in run 1 (`find_in_files`, folder/project panels, and
lifecycle/rescue/Zed patches), AN-08 (`trash_context.rs`), and the `feat/v0.6.0` follow-ups. It
found 0 confirmed vulnerabilities and 1 `needs_validation` lead (independently verified in Phase 5
against `8cdfa57c` on `gpt-6.2-sol`).

## Decision

| Record (fingerprint) | Decision | Proof |
|---|---|---|
| `notes_core.meta.agentnotes_metadata_folder_not_private` | `notes_core::meta::meta_folder_made` creates `.agentnotes` with `DirBuilder::new().mode(0o700)` and calls `Folder::ensure_private`; `PathList::read` also calls `Folder::ensure_private` (owner check refusing foreign UIDs, narrowing `mode & 0o700` without granting write to read-only `0500` owner directories, and clearing granting ACLs on both macOS and Linux via `safe_save::sys::{has_allow_acl, make_private}`). New `pins.json` and `agent-exclude.json` files are staged with `safe_save::FilePermissions::owner_only()` (`0600`). | `notes_core::tests::the_metadata_folder_is_owner_only` (asserts `.agentnotes` `0700`, `pins.json` `0600`, and narrowing of `0755` on read); `agentnotes::ops::tests::an_excluded_note_moves_only_with_its_exclusion` (proves read-only `0500` `.agentnotes` stays read-only) |
