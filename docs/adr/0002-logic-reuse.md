# ADR 0002 — Reuse Notepad++'s C++ behind an Objective-C++ façade

Status: accepted, 2026-11-09. Path: new app (see ADR 0005).

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Decision

Behavior-critical Notepad++ logic is kept as C++ and extracted from its Win32/UI classes into
`NppCore`: `Utf8_16` encoding I/O, uchardet detection, `EncodingMapper`, `Sorters.h`, the
functionList parser, XML format interpretation (from `Parameters.cpp`), macro and shortcut models,
and editing commands. Swift reaches it only through a thin Objective-C++ façade with pure
Objective-C headers: buffer ids, explicit-length bytes, commands, immutable results, `NSError`.
Swift owns AppKit, SwiftUI, orchestration and file coordination.

Each extracted file is classified in `docs/spec/portability-ledger.csv` as unchanged, compat-shim,
extracted (copied with Win32 calls replaced, diff kept), rewritten (with the reason), or generated
(written by a tool in `tools/` from pinned inputs, never edited by hand).

## Why

Every upstream fix stays recognizable: a change in `Utf8_16.cpp` or `BoostRegExSearch.cxx` maps to
the same file here. Swift cannot catch C++ exceptions, and the Swift/C++ importer has its own
lifetime rules, so exposing Notepad++ classes directly would spread those hazards; Objective-C++
sits naturally beside Scintilla's Cocoa layer.

## Rejected: rewrite the compatibility logic in Swift

It has the highest behavioral drift: each Notepad++ release would need its semantics re-derived
and re-implemented. Also rejected: direct Swift/C++ interop over Notepad++ classes (exceptions,
Win32 types and `Parameters` singletons would leak into Swift).

## Nextpad++ delta

Nextpad++ v1.1.2 reimplements formats and logic in Objective-C++ controllers
(`MainWindowController.mm`, 11,226 lines; `EditorView.mm`, 6,997 lines) and has no uchardet,
no Notepad++ `session.xml` with FILETIME, and no `shortcuts.xml` HMAC. Adopting it would mean
extracting this same core out of those controllers.
