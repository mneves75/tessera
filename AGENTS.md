# AGENTS.md — Tessera

Tessera (working name) is a GPL-3 native macOS app compatible with Notepad++ v8.9.9: it reads and
writes Notepad++'s configuration and data formats and matches its editing, search and encoding
behavior. The product name never contains "Notepad++" (a trademark).

**No real users yet.** No backward compatibility with earlier Tessera builds is kept: change
contracts and migrate every caller in the same change. Compatibility with *Notepad++* formats is
the product, not a legacy concern.

## Who does what

- The main session (Claude Fable 5.2) plans, specifies, reviews and accepts, and may keep the
  hardest parts (owner rule, 2026-11-10, replacing the 2026-11-09 rule).
- Code is written from a written spec by an Opus 5.5 subagent (medium effort), by Codex, or by
  `pi` with `opencode-go/deepseek-v4.1-flash`.
- The model that built a change never reviews it.
- Feature specs and their tickets live in `docs/specs/<feature>/`; normative behavior stays in
  `docs/spec/`.
- Merging to `main` is the owner's. Work happens on branches.

## Commands

```bash
./init.sh [--app] [--fuzz N] [--json PATH] [--print-plan]  # every check below in one run; results in tests.json; progress in progress.md
TESSERA_BUILD_ROOT=<dir> TESSERA_SWIFTPM_NO_SANDBOX=1 ./init.sh  # same, every path under <dir> (for a sandboxed verifier; --app refused)
swift build --scratch-path ~/Library/Developer/Tessera/build
swift test  --scratch-path ~/Library/Developer/Tessera/test-build
TESSERA_SNAPSHOT_DIR=<dir> swift test --scratch-path ~/Library/Developer/Tessera/test-build --filter SnapshotTests  # window PNGs, light and dark
./build.sh [--debug] [--open]          # installs ~/Applications/Tessera.app
tools/check-launch-window.sh           # installed app shows one window on a background launch (MAC-04)
tools/fuzz.sh <seconds>                # libFuzzer + ASan/UBSan on the loader and every lexer; needs Homebrew llvm
tools/check-advisories.sh              # OSV query per vendored component; exit 1 on a hit, 2 on a failed request
swift tools/gen-sci-constants.swift    # regenerates Sources/EditorKit/SciConstants.swift
swift tools/gen-language-menu.swift [--check]  # regenerates Sources/NppCore/editview/LanguageMenuStrings.h
(cd Sources/NppEngine && sed -n '5,/^# Sources\/NppCore\/upstream/p' ../../upstream.lock | grep -v '^#' | shasum -a 256 -c --quiet)  # vendored NppEngine files pristine
(cd Sources/NppCore/upstream && sed -n '/^# Sources\/NppCore\/upstream/,$p' ../../../upstream.lock | grep -v '^#' | shasum -a 256 -c --quiet)  # vendored NppCore files pristine
```

## Rules

- `Sources/NppEngine/{scintilla,lexilla,boostregex}` are pristine Notepad++ v8.9.9 copies hashed in
  `upstream.lock`. Never edit them. Portability goes in `Sources/NppEngine/compat/` (shim headers)
  or `Sources/NppEngine/bridge/`; an unavoidable patch is recorded in
  `docs/spec/portability-ledger.csv` first.
- Swift sees only the pure Objective-C headers `Sources/NppEngine/include/NppEngine.h` and
  `Sources/NppCore/include/NppCore.h`. No STL type, Scintilla pointer or C++ exception crosses them.
- `Sources/NppCore/upstream` holds pristine Notepad++ files, hashed in `upstream.lock`. Notepad++
  logic taken out of its Win32 classes lives in `Sources/NppCore/{session,editview}`: copied as
  written, each change marked `// upstream <file>:<line>: <what changed>` with a ledger row (ADR
  0007, 0009). Generated files there are never edited by hand.
- Scintilla owns document text and undo. SwiftUI state holds metadata, never the document's text.
- Every behavior cites its Notepad++ source (`path:line` at tag `v8.9.9`) in the spec chapter that
  owns it, and ships with a test that fails without it.
- Read before editing: [docs/spec/00-overview.md](docs/spec/00-overview.md),
  [docs/spec/01-architecture.md](docs/spec/01-architecture.md), the ADRs in [docs/adr/](docs/adr/),
  and the milestone in [docs/spec/15-roadmap.md](docs/spec/15-roadmap.md).
- Upstream reference clones live in git-ignored `.scratch/upstream/` (data only, never built).
- The UI is accepted on images: `SnapshotTests` renders the window offscreen in both appearances.
  The chrome's rules are `MAC-CHROME-*` in `docs/spec/12-macos-integration.md`.
- The prompt gate (`Workspace.isAsking`, `withPromptGate`) protects unsaved work: a change to it
  needs a failing test first.
