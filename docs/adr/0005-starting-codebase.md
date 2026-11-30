# ADR 0005 — Build a new app; use Nextpad++ as a reference, not a base

Status: accepted by the owner, 2026-11-09.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Context

Nextpad++ (nextpad.org; github.com/nextpad-plus-plus/nextpad-plus-plus-macos) is a free GPL-3
Objective-C++ port of Notepad++ to macOS and Linux, v1.1.2, with a native plugin host and
community-ported plugins. A desk assessment of its v1.1.2 source (commit `4d391f0`) against the
qualification criteria found:

| Criterion | Finding |
|---|---|
| Regex parity | Per-line `std::regex` by default; Notepad++'s whole-buffer Boost.Regex is opt-in (`CMakeLists.txt:31–38`) |
| UDL parity | Its `src/LexUser.cxx` changes behavior, not only portability: line-start detection rewritten and a block removed |
| Retained Notepad++ logic | No uchardet; no Notepad++ `session.xml`/FILETIME reader found; no `shortcuts.xml` HMAC |
| Engine versions | Scintilla 5.6.0 / Lexilla 5.4.7 (Notepad++ v8.9.9: 5.6.9 / 5.5.5) |
| Separability | Logic concentrated in two Objective-C++ controllers (18,000+ lines) |
| Stack | Objective-C++, CMake, macOS 11+; no Swift |

## Decision

The owner chose to build Tessera anyway (2026-11-09) for exact v8.9.9 parity and a Swift 6 /
SwiftUI codebase. Nextpad++ stays a reference: its Cocoa-layer fixes and build defines may be
studied and, being GPL-3, reused with attribution, each entry recorded in the portability ledger.

## Rejected: contribute to or fork Nextpad++

Cheaper to a working app and ahead on plugins and Linux. Rejected because reaching v8.9.9 parity
there means replacing its regex default, its UDL lexer, its format layer and its engine versions,
inside large controllers, in a language and stack the owner does not want to grow.
