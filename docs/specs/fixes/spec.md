# Fixes found by the 2026-11-10 audit

Status: X1–X5 and X7 applied on 2026-11-11; X6 not applied (see its section). Each fix is test-first: the test is written, seen
failing on the current code for the stated reason, and only then is the code changed. A fix whose
test cannot be made to fail is not applied; it goes back to the review list with what was tried.
A defect that survives two fixes stops the work with a failure report.

Runs after M4a T2, one writer in the tree.

## X1 — The scratch view records an owner it did not attach

`BufferStore.attachScratch(to:)` (`Sources/EditorKit/BufferStore.swift:340–345`) ignores the
Boolean `Editor.attach` returns. `attach` returns false and keeps the old document when the
target document was already released (`Editor.swift:210–214`). The store then records the
released buffer as the scratch view's owner, so a later `isDirty`, `text` or `isEmpty` on that
buffer reads another buffer's document.

Fix: when the attach fails, the scratch view's owner and `scratchBuffer` stay what they were.
Test: release a buffer's document, ask the store for that buffer's editor, and check the scratch
view still reports the previous owner and the previous document's text.

## X2 — A file that is read-only on disk is saved as user read-only

`entry.isUserReadOnly = buffer.isReadOnly` (`Sources/EditorKit/Session.swift:555`) writes
`SCI_GETREADONLY`, which is true for a user toggle **or** a read-only file. Notepad++ writes the
user flag only (`Parameters.cpp:4874`; `Buffer.h` keeps `_isUserReadOnly` apart from
`_isFileReadOnly`). A file that was read-only on disk therefore reopens read-only from the
session even after it became writable.

Fix: the session entry takes the user flag alone. If EditorKit has no separate user flag yet,
add the smallest one (set by the user read-only command, which is M5; until then it is always
false) and restore applies only it. Test: capture a session with a file whose permissions are
0444; the entry's `userReadOnly` is false; make the file writable, restore, and the buffer is
writable.

## X3 — A failed snapshot payload write is silent

`SessionController.snapshot(_:of:)` calls `snapshots.snapshot(buffer)` outside the `do`/`catch`
that reports errors (`Session.swift:453`), and the `willDeactivate` hook swallows the throw with
`try?` (`:502`). A full disk or an unwritable backup folder then loses crash recovery with no
message.

Fix: a payload write failure reaches `reportError` exactly as a session write failure does.
Test: inject a failing payload writer, switch tabs, and the error handler receives the error;
the buffer stays marked as changed since its last snapshot, so the next snapshot retries.

## X4 — A non-finite date reports two errors

`+[NPCSession fileTimeFromDate:error:]` (`Sources/NppCore/bridge/NPCSession.mm:489–496`) assigns
`*error` twice for a non-finite date: first `FileTimeOutOfRange`, then `NotFinite`.
`FileTime.swift:27` maps code 7 to `.notFinite`, so the second is the intended one.

Fix: delete the first assignment. Test first: `fileTime(from:)` with `Date(timeIntervalSince1970:
.infinity)` and `.nan` throws `.notFinite` (this may already pass; then it pins the behaviour
before the dead line goes, and the report says so).

## X5 — New documents use the system's line ending (owner decision, 2026-11-10)

`Buffer.newDocumentEOL` is `.windows` (`Sources/EditorKit/Buffer.swift:272`), so a new document
on macOS types CR LF. Notepad++'s default is `EolType::osdefault` (`Parameters.h:498`), which its
Windows build defines as `windows` (`NppConstants.h:175`). The value means "this system's line
ending"; on macOS that is LF.

Fix: `newDocumentEOL` is `.unix`. It also applies where a loaded file has no line break at all
(ENC-EOL-1). Spec first: amend ENC-EOL-1 in `docs/spec/05-encodings.md` and add a row to
`docs/spec/windows-mapping.md`. Test: a new document's `eol` is `.unix` and Enter inserts `\n`;
a one-line file with no line break loads as `.unix`. Tests that pin `.windows` for a new or
break-less document move to `.unix`; tests about files that contain CR LF do not change.

## X6 — Snapshot payloads are written durably (not applied)

`SnapshotStore.writeAtomically` (`Sources/EditorKit/Session.swift`) writes with
`Data.write(options: .atomic)`, which does not `fsync`; `DocumentIO`'s writer does. A
crash-recovery payload should survive power loss.

Not applied on 2026-11-11, under this spec's own rule: no test could be made to fail on the
current code.

- The payload's mode is already 0600 after a first write and after a rewrite.
- A link cannot be planted at the temporary name: it is a random UUID.
- A link planted at the payload name is refused by the current writer. `DocumentIO`'s writer
  resolves links on purpose (a document saved through a symbolic link must reach its target), so
  routing payloads through it, as this section first proposed, would follow that link and
  overwrite its target. The proposed fix was wrong.
- `fsync` itself is not observable from a test.

It stays on the owner's review list: the remaining gap is durability only, and closing it means
adding an `fsync` to the payload writer on trust, without a test that can fail. It belongs with
the M2b correction, which owns `Session.swift`.

## X7 — The save panel is a sheet when there is a window

`AppPanels.save` (`Sources/Tessera/AppPanels.swift:32`) uses `runModal` even when the workspace
window exists, unlike every other prompt since slice 2e.

Fix: `beginSheetModal(for:)` when there is a window; `runModal` only without one. The prompt
gate around the save commands is unchanged. Test: the existing `PromptGateTests` pattern with an
injected panel shows the save commands still run inside the gate and cancel cleanly.

## Decided, no change (owner delegated the decision, 2026-11-10)

- Close All stays on ⇧⌘W: it is Notepad++'s default through the Ctrl→⌘ rule, which the
  `shortcuts.xml` import (M5) will apply to every command. Apple's ⌥⌘W convention is recorded in
  `windows-mapping.md` as a known difference.
- *Encode in ANSI* and *Convert to ANSI* stay in the Encoding menu, disabled: the menu keeps
  Notepad++'s layout, and ENC-SYS-1 explains why they cannot run.
- UI text stays English until M7, when Notepad++'s own localisation files are read; translating
  literals by hand now would be replaced then.
- The editor font is the theme's (STYLE-FONT-1): Courier New maps to Menlo.

## Left for the M2b milestone

The six core defects in `docs/verification/2026-11-10-m2b-core.md`; the duplicated planners,
predicates and writers the app integration will collapse (`docs/specs/cleanup/spec.md`); the
seven suspected bugs of the audit (session timestamp applied to every restored entry, an empty
visible main view after restore, a stale ⌃Tab walk, a stale owner after a failed show, an
orphaned payload, a spurious first rewrite), each of which needs a failing test before it is
called a bug. "Save As to a `.cpp` name does not apply the lexer" is taken by M4a T2.
