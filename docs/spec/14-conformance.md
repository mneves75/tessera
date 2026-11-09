# 14 — Conformance

## Two kinds of proof

1. **Tessera tests** (`swift test`): unit and integration tests in Swift Testing, plus round-trip
   tests over every shipped Notepad++ resource (themes, UDLs, functionList files, langs, stylers).
2. **The oracle**: results captured from real Notepad++ v8.9.9 and replayed against Tessera.

## The oracle (built in M1, grows each milestone)

- **Reference binary:** official `npp.8.9.9.portable.arm64.7z`, SHA-256 and GPG signature verified
  against the release, in a Windows 11 ARM64 VM (UTM on the build Mac), one VM snapshot per
  reference profile ([00-overview.md](00-overview.md)).
- **Driver:** a small reference-harness plugin (C++, built for Windows) that reads a JSON operation
  script, sends the documented `NPPM_*` and `SCI_*` messages, and writes a JSON result: document
  bytes (base64), selections, match spans, replacement output, settings files written, errors.
  Clean `-settingsDir` per run.
- **Fixture format:** `Fixtures/<area>/<id>/{input.*, script.json, expected.json}`; ids are stable
  and cited by the spec chapters.
- **Comparison:** an EditorKit test target replays each `script.json` against Tessera and diffs
  `expected.json` field by field.
- **Required golden sets:** regex replace with zero-length matches and supplementary characters;
  Extended mode escapes; malformed encodings and lossy save; column editor; every sort per
  profile; macros; session recovery.

Until a fixture exists for a behavior, its chapter marks the behavior **unverified**.
