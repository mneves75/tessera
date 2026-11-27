# Tessera 0.2.2 — Swift build (archived)

The first Tessera: Swift 6, SwiftUI + AppKit, with Notepad++ v8.9.9's own Scintilla, Lexilla and
Boost.Regex vendored byte-identical (`upstream.lock`). Released as `v0.2.2` (`80e2e04`) on
2026-11-13 and archived here on 2026-11-15 when Tessera moved to Rust and Zed's editor
([ADR 0011](../../docs/adr/0011-rust-on-zed.md)).

It still builds and tests from this folder:

```bash
./init.sh            # build, test, release build, upstream locks, generators; results in tests.json
./build.sh --open    # installs ~/Applications/Tessera.app
```

What is here: the sources and tests, the tools and scripts, `upstream.lock`, the last
`tests.json` and `progress.md`, the feature specs (`docs/specs/`), the verification records
(`docs/verification/`) and the portability ledger (`docs/portability-ledger.csv`). The normative
behavior chapters stay at the repository root in `docs/spec/`; the ADRs stay in `docs/adr/`.

Nothing here changes except to keep it building. New work goes into the Rust workspace at the root.
