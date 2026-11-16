# ADR 0018 — Vendored `project`: every save carries its buffer

Status: accepted, 2026-11-16 (owner decision; ticket
[save identity](../specs/m1-encodings/ticket-save-identity.md)).

## Context

Zed v1.28.1's `LocalBufferStore::save_local_buffer` (`crates/project/src/buffer_store.rs:389-455`)
reads the buffer's rope, line ending, encoding and BOM flag and its version in one synchronous turn
(`:402-406`), then calls `Worktree::write_file`, which reaches `Fs::save` or `Fs::write` with only
the path and the bytes (`crates/worktree/src/worktree.rs:1845-1883`). Tessera's `Fs` had to guess
which document a write was for: from the bytes (a BOM or UTF-16 tag) and from whichever document
owned the path when the write arrived. A write held across an ownership change (a Save As that moved
the buffer, a twin document opened on the old path) was then written in another document's format,
or raw. Four fix rounds on that inference failed review (Codex m1c-m1f).

## Decision

Vendor `crates/project` and add one hook to `save_local_buffer`: a gpui `Global`,
`BufferWriter`, which, when set, is called in place of `worktree.write_file` with the buffer entity,
the worktree, the relative path and whether the save is a Save As. Tessera's writer reads the
buffer's snapshot and format in the same synchronous turn as Zed's `version`, encodes with
`npp_core::doc::encode`, writes through the one door shared with `Fs` (`safe_save`), and then repeats
`write_file`'s tail (`worktree.rs:1885-1917`) to return the `File`. Unset, upstream's call stands.
It is a `Global`, not a static, because tests share a process.

- A second `Global`, `BufferLoads`, is called in `LocalBufferStore::open_buffer` before
  `worktree.load_file` with the file's absolute path; what it returns lives until the load has
  added the buffer or failed (Codex m1h). Tessera claims the file for that long, so a write cannot
  land between an open's read and its document, while a project search, which reads through the
  same `Fs::open_sync` (`project_search.rs:838`) and builds no buffer, claims nothing.
- `vendor/zed/project/` is upstream at the pinned tag byte for byte, without the `LICENSE-GPL`
  symlink, plus `vendor/zed/project.patch`; `tools/vendor_zed.py` builds both vendored crates the
  way ADR 0016 describes for `language`, and `--check` fails on any difference.
- `Fs::save` and `Fs::write` refuse a path an open document owns, so a save that bypasses the hook
  is refused, never written raw.

## Rejected

- **Inference in `Fs` from bytes and path ownership** (the 0.3.x design): a delayed write has no
  identity left by the time it arrives.
- **Vendoring `worktree` and passing an id through `write_file`.** The same patch size in a crate
  with more dependents, and `project` still decides which buffer is saved.
