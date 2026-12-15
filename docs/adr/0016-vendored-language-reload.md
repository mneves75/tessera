# ADR 0016 — Vendored `language` for the reload race

Status: accepted, 2026-11-16 (M2 ticket 1, [plan](../specs/m2-lifecycle/plan.md)).

## Context

Zed v1.28.1's `Buffer::reload_impl` (`crates/language/src/buffer.rs`) captures `prev_version` when
a reload starts (`:1691`), reads the file, computes a diff against the buffer as it is then, and
applies that diff when the buffer has not changed since the diff began (`:1740`,
`this.version() == diff.base_version`). Text typed after the reload started but before the diff
began is part of the diff's base, so the diff deletes it and `did_reload` (`:1777`) marks the buffer
clean: typed text is lost without a question. Every Zed caller of `reload` and
`reload_with_encoding` shares the path: `BufferStore::reload_buffers` (`buffer_store.rs:821`; the plan's
finding 4 lists the paths that reach it, `ReloadNeeded` among them), the encoding selector (`encoding_selector.rs:299`),
the project panel (`project_panel.rs:2721`) and the git panel (`git_panel.rs:3331`).

## Decision

Vendor `crates/language` and change one comparison: `:1740` compares `this.version()` with
`prev_version`. A reload that raced an edit takes the existing else branch (`:1757-1767`), which
keeps the buffer's text and sets `has_conflict` when the file differs. `did_reload` and
`project/src/buffer_store.rs` are untouched.

- `vendor/zed/language/` is upstream at the pinned tag byte for byte, without the `LICENSE-GPL`
  symlink, plus `vendor/zed/language.patch`. The one file that cannot be byte for byte is
  `Cargo.toml`: outside Zed's workspace no `workspace = true` key parses, so
  `tools/vendor_zed.py` generates it from upstream's manifest, writing out each workspace key from
  Zed's root `Cargo.toml` (Zed crates become git dependencies at the pinned tag) and leaving out
  `[lints]` and `[dev-dependencies]`, which only Zed's own workspace builds.
- `tools/vendor_zed.py --check` rebuilds the tree from cargo's checkout of the revision in
  `Cargo.lock`, applies the patch with no fuzz, and fails on any differing, missing or extra file.
  `init.sh` runs it. A Zed bump reruns the script without `--check`; a patch that no longer applies
  fails loudly instead of moving.
- A reload that raced an edit drops its result sender, as upstream's else branch always did, so
  `reload()`'s receiver yields `Canceled` and `BufferStore::reload_buffers` returns an error for
  that buffer.

## Rejected

- **Tessera's own reload over the public `diff`, `apply_diff` and `did_reload`.** Zed's own callers
  of `reload` would still race.
- **A hand-edited vendored copy.** The difference from upstream cannot be recovered at the next tag.
