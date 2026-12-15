# Vendored C and C++ under sanitizers

Tessera parses every opened document with C and C++ it does not write: Lexilla 5.5.5 (colouring),
Notepad++'s Boost regex search (`npp_regex`) and uchardet (encoding detection). A hostile file
(threat T1, `docs/spec/01-architecture.md`) reaches that code before the user does anything, so a
memory error there is the cheapest way into the process. Two tools look for one.

- **`tools/native_sanitizers.sh`, check `sanitizers` in `init.sh`.** Builds the three crates' C and
  C++ with AddressSanitizer and UndefinedBehaviorSanitizer (Apple clang, `-fno-sanitize-recover=all`)
  into `$CARGO_TARGET_DIR-sanitizers`, refuses a test binary that lacks the sanitizer hooks, and
  runs those crates' tests. Any report fails the check. It is deterministic and runs on every
  `init.sh`. Rust is not instrumented (that needs nightly); the borrow checker and the ordinary
  test run cover it.
- **`tools/fuzz.sh <seconds> [lexilla|regex|uchardet …]`, opt-in.** Builds a libFuzzer harness per
  library (`tools/fuzz/*.cpp`) against the same sources and defines as each crate's `build.rs`,
  under the same sanitizers, with Homebrew's llvm (Apple's clang ships no libFuzzer runtime;
  nothing is installed). Output stays under `$TESSERA_BUILD_ROOT/fuzz`: the corpus persists between
  runs, seeds (Lexilla's per-lexer examples plus a few hand-made inputs) are rewritten each run,
  reproducers land in `findings/`. Exit 0 clean, 1 a report, 2 setup. A campaign is a search, not
  a check, so `init.sh` never runs it.

Each harness keeps the owning Rust wrapper's preconditions, so a report is a defect Tessera can
reach rather than a misuse no caller makes:

| Harness | Wrapper contract it keeps |
|---|---|
| lexilla | any lexer from the catalogue, any bytes, keywords from the input, fold properties, colourising from line starts, one in-bounds edit followed by a restyle (`crates/lexilla/src/lib.rs`) |
| regex | `&str` only: pattern and format scrubbed to valid UTF-8 without NUL, a non-empty pattern, `\x{…}` formats refused, the `FindFlags` words Tessera builds, positions within the text in both directions (`crates/npp_regex/src/lib.rs`) |
| uchardet | one `handle_data` over the bytes, then `data_end` (`crates/uchardet/src/lib.rs`) |

A finding becomes, in this order: a deterministic test in the owning crate that fails under
`tools/native_sanitizers.sh`, the smallest fix in the vendored source marked `Tessera:`, the
crate's `SHA256SUMS`, and a row in `docs/spec/portability-ledger.csv`. A report outside the
wrapper's contract (for example invalid UTF-8 handed straight to the regex C ABI, which `&str`
makes impossible) is recorded as such and the harness tightened, not the library patched.

## Acceptance

- `./init.sh` runs `sanitizers` and it passes; with the `LexNsis.cxx` correction reverted, the
  NSIS past-end test in `crates/lexilla/tests/fuzz.rs` makes it fail with an AddressSanitizer
  report.
- `tools/fuzz.sh 600` builds all three harnesses and ends clean, or every in-contract reproducer
  in `findings/` has a test, fix, checksum and ledger row as above.
