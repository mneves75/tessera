# ADR 0013 — Regex engine for Notepad++ search

Status: proposed, 2026-11-15. Decided at the start of M3 against the SRCH fixtures of
[04-search.md](../spec/04-search.md). Until then Tessera uses Zed's search bar as it is.

## Context

Notepad++ v8.9.9 searches with Boost.Regex 1.92 over a UTF-16 view of the UTF-8 document
(`UTF8DocumentIterator.cxx:155–165`) and formats replacements with Boost `format_all`. Zed v1.28.1's
search (`crates/project/src/search.rs`) uses `fancy-regex` 0.19 and its `$1`/`${name}` expansion.

## Evidence (probe `.scratch/spike-e2`, 2026-11-15)

`fancy-regex` 0.19.0 against Boost's expected results:

| Case | fancy-regex | Boost |
|---|---|---|
| `(?<=a)b`, `foo=\Kbar`, `a\r?\nb` (the archived EngineTests) | same | — |
| atomic `(?>a+)b`, possessive `a++b`, conditional `(a)?(?(1)b\|c)`, `[[:digit:]]`, `(?<name>…)`, `(?<=ab\|c)d` | same | — |
| `\Qa.b\E` | compile error | matches `a.b` |
| `a\hb` on `a b` | no match (silent) | matches |
| `\((?:[^()]\|(?R))*\)` on `(a(b))` | `2..5` | `0..6` |
| `^.{2}$` on U+1F600 | no match | matches (two UTF-16 units) |
| replacement `\2=\1`, `[$&]`, `\U$1\E!`, `(?1yes:no)` | left literal | `v=k`, `[ab]`, `AB!`, `no` |

## Options

1. `fancy-regex` with a pattern translator (`\Q…\E`, `\h`, `\v`, `\<`, `\>`) and Tessera's own
   `format_all` formatter. Pure Rust, already in the dependency graph; every Boost feature becomes a
   translation rule, and a silent difference (`\h`) is the failure mode.
2. PCRE2 (`pcre2` crate) plus Tessera's formatter. Covers `\Q…\E`, `\h`, `(?R)`; lacks Boost's
   `\<`/`\>` and UTF-16 unit semantics; adds a C library.
3. Boost.Regex through a C++ shim over Notepad++'s own iterator (the archived build's approach,
   ADR 0008). Exact parity including error texts; adds a C++ build and an FFI boundary.

Every option needs a replacement formatter for `format_all`; the formatter is pure and is written
first in M3 whichever engine wins.
