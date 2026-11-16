# Reads keyed by path, not by document

Status: open
Type: defect
Owner: unassigned

ADR 0017 gave each save its buffer: the writer encodes the buffer's own text and format, so a
write never takes another document's format. The read side still goes by path. Two documents can
hold the same file (two windows, or a Save As onto a file another window opens later), and then:

- `Documents::reload` (`crates/tessera/src/documents.rs`, the `.find()` by path) picks the first
  document with that path, so a reload's bytes are decoded in that document's options even when
  the buffer Zed is reloading is the other one.
- `Bindings` (`crates/tessera/src/fs.rs`) holds one `FileBinding` per path, so the second
  document's read rebinds the path and the first document's next save is checked against the
  other read (ENC-SAVE-1, K-series).

Zed's `Fs::load_bytes` and `open_sync` carry only a path, so the fix needs the buffer on the read
door, as the save door got it: a second hook in the vendored `project` (`buffer_store.rs`, the
local buffer's open and reload), or a per-buffer read through `LocalBufferStore`. Decide in an ADR
before coding; the ledger row for `buffer_store.rs` changes with it.

Done when a test with two documents of one file, in different formats, reloads each in its own
format and saves each against its own read, and fails without the change.

Found while writing ADR 0017 (docs/specs/m1-encodings/ticket-save-identity.md, "Decisions").
