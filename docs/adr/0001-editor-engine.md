# ADR 0001 — Editor engine: Notepad++'s own Scintilla Cocoa build

Status: accepted, 2026-11-09.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Decision

The editor is Scintilla 5.6.9's Cocoa `ScintillaView`, hosted in SwiftUI through
`NSViewRepresentable`, compiled from the `scintilla/`, `lexilla/` and `boostregex/` trees of
Notepad++ v8.9.9 itself. Those trees are vendored byte-identical (`upstream.lock`); portability
comes from shim headers in `compat/` and our bridge, never from editing upstream files.

## Why

Compatibility dominates. Only Scintilla runs Notepad++'s lexers, its UDL lexer (`LexUser.cxx`,
which exists only in Notepad++'s Lexilla copy), its fold levels, rectangular and multi-caret
editing, and its Boost.Regex integration (`SCI_OWNREGEX`) as the same code. Scintilla supports
Cocoa officially, documents above 2 GB on 64-bit, and screen readers.

## Rejected: STTextView 2.4.1 (TextKit 2)

The best native option: maintained, GPL-3-compatible, multi-cursor, SwiftUI wrapper. It has no
Lexilla integration, no folding and no column mode, so matching Notepad++ would mean writing and
maintaining a parallel lexer, UDL, folding and regex implementation forever. Also considered and
rejected: CodeEditSourceEditor ("not ready for production"), Runestone (iOS only), SwiftUI
`TextEditor` (no gutter, no multi-cursor; WWDC26 session 370 advises wrapping NSTextView instead).

## Consequences

- Text drawing is Scintilla's Quartz/CoreText path, not TextKit: no Writing Tools in the editor.
- Swift packaging, IME composition (Nextpad++ had to fix a missing caret, its issue #361; status
  in upstream Scintilla unverified), VoiceOver quality, dark mode colors and Liquid Glass chrome
  are our work and get tests or manual checks per milestone.
