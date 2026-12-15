# ADR 0004 — A buffer store, not NSDocument

Status: accepted, 2026-11-09.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Decision

A main-actor `BufferStore` owns every Scintilla document and its reference count. A window has two
editor groups; tabs hold buffer references; cloning a buffer to the other view attaches the same
document (shared text and undo). Per-view state (selection, scroll, folds) belongs to the view.
Save, revert, close, external-change handling and snapshot recovery are implemented explicitly,
following [01-architecture.md](../spec/01-architecture.md).

## Why

Notepad++'s model is one window, two views, buffers shared between them, and a session that
restores unsaved edits from snapshots without saving over the original. That maps to Scintilla's
document API (`SCI_CREATEDOCUMENT`, `SCI_SETDOCPOINTER`, `SCI_ADDREFDOCUMENT`,
`SCI_RELEASEDOCUMENT`) directly.

## Rejected: NSDocument per file

NSDocument supports several windows per document, but an `NSWindowController` belongs to one
document at a time, so a window holding two independently selected buffers needs custom
coordination anyway, and NSDocument's autosave-in-place and versions conflict with Notepad++'s
snapshot semantics. Cost accepted: we implement save/close coordination and recovery ourselves.

## Nextpad++ delta

Nextpad++ links two views as "clone siblings" (`EditorView.mm:360–402`) instead of a store; its
add-ref/release ordering there is a useful reference for the release-before-detach rule.
