# Cleanup: dead code, test-only hooks, session test consolidation

Status: C1, C2 and C3 done on 2026-11-11 (built by pi with `opencode-go/deepseek-v4.1-flash`).
It ran after the UI slices, with no other writer in the tree. Every item is behaviour-preserving: the gate is the compiler, both `upstream.lock`
checks and an unchanged full suite. Bug fixes are not here; they are test-first work of their own.

## Rule for "unused"

A symbol with no caller is **staged** when a roadmap milestone or an open M2b step names its
caller, and **dead** otherwise. Staged code stays. Checked on 2026-11-10 with `rg` over `Sources/`
and `Tests/`:

| Symbol | References | Class | Decision |
|---|---|---|---|
| `DefaultCodePage.namedLanguages` (`DefaultCodePage.swift:30`) | definition only | dead | delete |
| `EOLType.lineBreak` (`Encoding.swift:62`) | definition only | dead | delete |
| `UniMode.isUTF16` (`Encoding.swift:28`) | definition only | dead | delete |
| `SessionController.captureForQuit`, `writeCaptured`, `SessionSettings.snapshotInterval` | definition only | staged: M2b app integration (quit, timer) | keep |
| `SessionStoreError.backupFailed`, `.verifyFailed` | never constructed | staged: the M2b core is not accepted and its correction may need them | keep; decide in the M2b correction |
| `QuitPlan`, the session layer | tests only | staged: M2b app integration | keep |
| `Editor.regexSearch`, `BoostRegexError` | tests only | staged: M3a | keep |
| `NPCEncoding codePageForCharsetName:` | no Swift caller | staged: declared-encoding detection (`05-encodings.md`) | keep |
| `DocumentIO.bytes(fromDocumentBytes:codePage:)` | tests only | undecided | owner's review list |

## C1 — Remove the dead symbols

Delete the three dead symbols above. In `Buffer.convert(to:ansiCodePage:)` (`Buffer.swift:590–606`
region) remove the repeated `guard mode != encoding.uniMode` and the `mode != .ansi` condition
that an earlier guard already settled; the existing encoding tests pin the behaviour. Fix the
target comment at `Package.swift:69`, copied from EditorKit onto NppCore.

## C2 — The test-only load refusal leaves the release build

`NPETestRefusesNextDocumentLoad` and its check sit in the production bridge
(`Sources/NppEngine/bridge/NPEEditorView.mm:31–34`, `:296–300`), and `NppEngineTesting.h` is
exported through the umbrella header. Compile the flag, its setter and its check only in debug
builds (`#if DEBUG` in the bridge and the header), so `swift build -c release` contains none of
it. Tests run in debug and keep working. Check: `nm` on the release product shows no
`NPETestRefuseNextDocumentLoad` symbol; the debug suite still passes.

## C3 — Session tests by topic, one fixture

`SessionCorrectionsTests.swift` (705 lines) and `SessionFinalTests.swift` (565 lines) are named
after review rounds, and four files each define the same `Fixture`, `fixture()`, `controller()`,
`open()` and `edit()`.

- `TestSupport.swift` gains one `SessionFixture` (temporary root removed on deinit, settings
  directory, workspace, decisions, controller, `open`, `edit`, `relaunch`, `payloads`) and the
  session XML builders.
- Three topic files remain:
  - `SessionTests.swift`: `session.xml` format, the `NPCSession` bridge, FILETIME, `SessionStore`
    read, write, backup and quarantine recovery.
  - `SessionFileTests.swift`: `SnapshotStore`, capture, close hooks, settings, directories.
  - `SessionLifecycleTests.swift`: restore, crash recovery, MAC-LAUNCH-1, `QuitPlan`.
- Every `@Test` moves to the file that owns its topic, with its name and assertions unchanged.
  `SessionCorrectionsTests.swift` and `SessionFinalTests.swift` are then deleted.
- Two tests may merge only where they run the same setup and steps; the merged test keeps every
  assertion of both. No other test is dropped. Before and after, the count of `@Test` functions
  and of `#expect`/`#require` calls is reported; the assertion count may not fall.
- The `SessionReentrancyProbe` XCTest child-process probe moves with its test and keeps its
  environment gate.

## Result (2026-11-11)

- C1: the three dead symbols and the duplicate guards in `Buffer.convert` are gone.
- C2: `nm` on the release product finds no `NPETestRefuseNextDocumentLoad`; the debug product has
  it and the suite uses it. `DEBUG` is defined for the engine target in debug builds only.
- C3: 66 `@Test` functions before and after, the same 67 function names, no test merged.
  `#expect` calls 349 before and after. `#require` calls went from 88 to 85 because the four
  copies of the `open()` helper, each with one `#require`, became one in the shared fixture; no
  test body lost an assertion. Suites went from 24 to 22.

## Second opinion (Gemini, plan mode, 2026-11-10)

Gemini was given the EditorKit sources and the six session test files and asked for an ordered
simplification plan under the same constraints.

| | This spec | Gemini |
|---|---|---|
| Dead symbols | 3 symbols and the duplicate guards (about 30 lines) | the same, plus `DocumentIO.bytes(fromDocumentBytes:)`, two `SessionStoreError` cases and two "unreachable" catch clauses (about 39 lines) |
| Duplicate writers, loaders and predicates in `DocumentIO`, `BufferStore`, `Buffer`, `Workspace`, `Session`, `Termination` | deferred to the M2b app integration, which rewrites those files | merged now (about 166 lines) |
| Session tests | three topic files and one fixture | the same shape, with a test-by-test mapping (about 430 lines) |
| Total removed | about 460 lines | about 635 lines |

Gemini's plan deletes more. The difference is the 166 lines of merges in files whose M2b work is
checkpointed but not accepted, with six recorded defects open. Merging there now would mix
refactoring into an unverified base, so those merges are adopted as the first step of the M2b
correction instead of this cleanup. C3 adopts Gemini's test mapping.

Not adopted at all: removing the nested `withPromptGate` calls in `askAboutClosing`. The prompt
gate is the Part B data-safety fix; it changes only with a failing test that shows a nested call
is redundant.

Adopted as a finding: `SnapshotStore.writeAtomically` (`Session.swift:386–402`) writes payloads
with `Data.write(options: .atomic)`, which does not `fsync`, while `DocumentIO`'s writer does.
A crash-recovery payload should survive power loss. Routing payload writes through
`DocumentIO.writeAtomically` fixes that and removes the second writer; it goes to the M2b
correction with a test.

## Verification

`swift build` and `swift build -c release`; `swift test`; both `upstream.lock` checks;
`git diff --check`; the `nm` check of C2; the before and after test and assertion counts of C3.
