# ADR 0014 — Charset detection with Notepad++'s uchardet

Status: accepted, 2026-11-16 (M1, ticket 4 of [the M1 plan](../specs/m1-encodings/plan.md)).

## Context

ENC-LOAD-1 step 2 ([05-encodings.md](../spec/05-encodings.md)): with no BOM and *Autodetect
character encoding* on, Notepad++ v8.9.9 asks uchardet for a charset name over the first load
block (`FileManager::detectCodepage`, `Buffer.cpp:1934-1945`), ignores a TIS-620 answer and maps the
name to a code page through `EncodingMapper`. The detector is the copy Notepad++ vendors in
`PowerEditor/src/uchardet`: Mozilla's universalchardet with BYVoid's C binding, 6,898 lines of
C++ in its `.cpp` and `.h` files. ADR 0011 admits C++ from Notepad++ only where an ADR decides it.

## Decision

`crates/uchardet` compiles that directory and exposes one safe function,
`uchardet::detect(&[u8]) -> Option<String>`: the name uchardet reports, `None` for its empty answer
(pure ASCII, or no confident prober). It makes one `uchardet_handle_data` call and one
`uchardet_data_end`, as `detectCodepage` does. The TIS-620 rule and the name-to-code-page mapping
stay in `npp_core`, which owns ENC-LOAD-1.

- **Sources.** `crates/uchardet/upstream/` is `PowerEditor/src/uchardet` at v8.9.9, the archived
  build's copy (`archive/swift/Sources/NppCore/upstream/uchardet`, removed in 0.6.0; see tag `v0.5.0`), with one correction: Tessera
  0.4.1 gives `nsSMState` the fixed underlying type `PRUint32`, because the state tables store
  intermediate states up to 15, and an enum without one holds only 0-3. UndefinedBehaviorSanitizer
  exposed the invalid loads; the [portability ledger](../spec/portability-ledger.csv) records
  the exception. `SHA256SUMS` lists every file. The test
  `vendored_sources_match_sha256sums` fails when a file changes, appears or disappears.
  `.gitattributes` keeps the CR LF files as they are.
- **Build.** `build.rs` compiles every `upstream/*.cpp` with `cc` 1.4.3 as C++20, the archived
  build's `cxxLanguageStandard`. It adds no defines (the archived build's `_stricmp`, `_wcsicmp`
  and `NDEBUG` served other files) and turns warnings off for the vendored code. It includes
  `<cstdint>` ahead of every file (`-include cstdint`): `nsCharSetProber.cpp` uses `uintptr_t`,
  which MSVC and libc++ reach through other headers and libstdc++ does not, and Agents Notes builds
  this crate on Linux. The `*.tab` files
  and `README.TXT` are not build inputs, as in the archived `Package.swift`: the distribution
  tables are compiled in through `CharDistribution.h`.
- **Dependencies.** Only `cc` (build-only). `cc` 1.4.3 was already in `Cargo.lock`
  (`cargo tree -i cc` shows it under `cmake`, `aws-lc-sys` and Zed's `client`), so the lock gains
  only the `uchardet` package block. The crate has no runtime dependency.
- **Safety.** Each call owns its detector, and a `Drop` guard deletes it; the name is copied
  before the delete. The only writable globals in the compiled library (`nm -m libuchardet.a`:
  25 `__DATA,__common` symbols) are the `const SequenceModel` and `const SMModel` tables
  (`LangCyrillicModel.cpp:311`, `nsMBCSSM.cpp:93`, …), filled by static initialization before
  `main` and only read afterwards, so `detect` is safe from any thread. A C++ exception escaping
  uchardet (only `std::bad_alloc` can) is outside the binding's contract: unwinding through
  `extern "C"` into Rust is undefined behavior. That is the exposure Notepad++ has, where
  `detectCodepage` catches nothing either.
- **Limit.** uchardet reads the length as `PRUint32` (`uchardet.cpp`), so a slice of 4 GiB or
  more is cut exactly as upstream would cut it. Notepad++ passes only the first block
  (128 KiB + 4, `Buffer.cpp:56`).
- **Licence.** MPL 1.1 / GPL 2.0 or later / LGPL 2.1 or later (the file headers). Tessera uses it
  under the GPL, which is compatible with GPL-3.0-or-later.

## Evidence

- `cargo test -p uchardet` (2026-11-16): `uchardet_matches_archive_corpus` passes. Its expected
  names come from the archived Swift tests, not from this crate: Shift_JIS text gives
  `"Shift_JIS"` and the Thai bytes give `"TIS-620"`. Pure ASCII giving no answer comes from
  `uchardet.h` (`""` "on failure or pure ascii"). The other tests
  cover empty and one-byte inputs, 2,000 seeded random inputs without a panic, and a 4 MiB input
  whose only non-ASCII bytes are at its end.
- `diff -r` of the upstream clone's `PowerEditor/src/uchardet` against the archived copy finds no
  difference.

## Rejected options

1. **A Rust port of uchardet.** 6,898 lines of probers, state machines and frequency models to
   re-derive and then re-verify, answer by answer, against the C++ they replace. Any divergence is
   a silently different encoding at load. The C++ is the reference, so compiling it gives parity
   by construction.
2. **`chardetng`** (0.1.17, already in the lock through Zed's loader). It is a different
   detector: by its README, it detects UTF-8 only when the caller allows it, never detects UTF-16,
   folds KOI8-R into KOI8-U and ISO-8859-8-I into windows-1255, and does not detect ISO-8859-3,
   -10, -14, -15 or -16. Its `guess` always returns an `encoding_rs` encoding, even for pure ASCII.
   It answers in WHATWG names (`windows-874`, not `TIS-620`), which are not the strings
   `EncodingMapper` matches, and it has no empty answer to signal "unknown".
