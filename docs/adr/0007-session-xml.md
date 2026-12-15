# ADR 0007 — `session.xml` through Notepad++'s own reader and writer

Status: accepted, 2026-11-09.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Context

`session.xml` must read every file Notepad++ v8.9.9 writes, and Tessera's output must diff cleanly
against Notepad++'s ([02-formats/session.md](../spec/02-formats/session.md)). Notepad++ reads it in
`NppParameters::getSessionFromXmlTree` (`Parameters.cpp:3416–3755`) and writes it in
`NppParameters::writeSession` (`Parameters.cpp:4830–5013`), through its `NppXml.h` wrapper over
pugixml 1.16 (MIT, vendored in the release, `PowerEditor/src/pugixml/`), saved with four-space
indentation (`NppXml.h:47–48`). The reader also shows a network-path whitelist dialog and calls
Win32 path functions, so it cannot compile unchanged.

## Decision

- Vendor `pugixml/` (with its `pugiconfig.hpp`) and `NppXml.h` byte-identical into
  `Sources/NppCore/upstream/`, hashed in `upstream.lock`.
- Extract the two functions, with the `Position`, `MapPosition`, `sessionFileInfo` and `Session` types (`Parameters.h:86–171`),
  into `Sources/NppCore/session/` as an **extract**: the bodies are copied, and each change is
  limited to replacing a Win32 or UI call with a compat function or an injected callback (the
  whitelist question, the error message boxes). Every change is a row in
  [portability-ledger.csv](../spec/portability-ledger.csv) and is marked in the code with the
  upstream line it replaces.
- Swift gets an immutable session value through the NppCore façade; it never sees XML.

## Rejected: Foundation `XMLDocument` in Swift

Removes the C++ extract, but re-implements about 520 lines of upstream logic (defaults, attribute
fallbacks, the FILETIME pair, fold and mark lists, file-browser roots) and serializes with a
different writer, so Tessera's files would not diff cleanly against Notepad++'s and every upstream
change to the format would have to be ported by hand.
