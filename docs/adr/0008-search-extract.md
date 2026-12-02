# ADR 0008 — Search through Notepad++'s own search functions

Status: accepted, 2026-11-09, under ADR 0002. Amended in part, 2026-11-10: the compat
`ScintillaEditView` lives in `Sources/NppCore/editview/`, not `search/`, because
[ADR 0009](0009-languages-and-styles-extract.md) creates it first and both extracts add their
members to it.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Context

The search behavior Tessera must match is not in Boost.Regex alone. It sits in
`FindReplaceDlg.cpp` at tag `v8.9.9`: `processFindNext` (`2972–3179`) picks the start position,
the empty-match flags, wrap-around and the not-found reason; `processReplace` (`3185–3317`)
decides whether the selection is the match; `processAll` (`3341–3462`) picks the range for each
operation; `processRange` (`3464–3846`) runs the loop with its replace-length delta; and
`Searching` (`132–296`) converts Extended escapes and centers the result. They run on
`ScintillaEditView` (`ScintillaEditView.cpp:2895–2969`) and are interleaved with dialog code:
status bar, focus, message boxes, macro messages.

Reading them turned up behavior no rewrite would reproduce by accident:

- A trailing backslash after a numeric Extended escape adds a NUL: `\x41\` searches `A\` plus
  NUL, while `ab\` searches `ab\` (`convertExtendedToString` does not reduce `charLeft` by the
  digits it consumed, `:191–197`).
- The byte length sent to Scintilla is the larger of the query's UTF-16 length and its UTF-8
  length up to the first NUL (`ScintillaEditView.cpp:2901–2909`), so `é\0` searches `é` only.
- A replacement is cut at its first NUL (`SCI_REPLACETARGET` with length −1, `:2947–2957`).
- Finding Previous at position 0 starts the search at −1 (`FindReplaceDlg.cpp:3029–3033`).
- The "matches empty strings" flag is set by Count and Mark and never cleared (`:3730`, `:3788`).

## Decision

- Extract those functions into `Sources/NppCore/search/` the same way ADR 0007 extracts the
  session code. The extract covers `Searching` (whole class), `FindOption`, `FindReplaceInfo`,
  `MatchPosition`, the `ProcessOperation`, `SearchType`, `FindStatus` and `FindNextType` enums,
  and the bodies of `processFindNext`, `processReplace`, `markAll`, `processAll`, `processRange`,
  `clearMarks`, `getScopeInfoForStatusBar`, `setStatusMessageNotFound`,
  `setStatusbarMessageWithRegExprErr` and `isSearchUnicodeCharOnAnsi`. They are copied as
  written. A change may only replace a Win32 or UI call with an injected callback, and each one
  is marked `// upstream FindReplaceDlg.cpp:<line>: <what changed>` and gets a row in
  `portability-ledger.csv`.
- The `ScintillaEditView` members these bodies and two menu commands call are copied as written
  into a compat `ScintillaEditView` in the same directory (`ScintillaEditView.cpp`/`.h` at
  `v8.9.9`): `execute`, `getSelection`, both `searchInTarget`, both `replaceTarget`,
  `replaceTargetRegExMode`, `showCallTip`, `clearIndicator`, `getCurrentDocLen`,
  `getGenericTextAsString` (`:2722`), `getSelectedTextToWChar` (`:2861`), `getWordRange`
  (`:3891`), `expandWordSelection` (`:3899`) and `markedTextToClipboard` (`:4739–4821`), whose
  `str2Clipboard` becomes a host call. The three `getGenericText` overloads (`:2733–2778`) arrive
  with Find All in M3b. The member list is closed: anything else the bodies need is an injected
  callback. `execute` sends the message to the view through an Objective-C
  protocol declared in `NppCore.h`:
  `- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam;`.
  `NPEEditorView` already has that method, so the conformance is declared in Swift and NppCore
  does not depend on NppEngine. No Scintilla pointer crosses into Swift.
  `getCurrentBuffer()->isReadOnly()` becomes a host question.
- The extract converts UTF-16 through NppCore's `WcharMbcsConvertor` (ENC-CP-1). Under ADR 0006
  every document is `SC_CP_UTF8`, so `isSearchUnicodeCharOnAnsi` is kept as written and never
  returns true.
- UI calls go to one Objective-C host protocol implemented in Swift: the status message (text,
  `FindStatus`, tooltip), whether the dialog is visible, focus requests, whether a macro is
  recording, "document modified by Replace All", the In-selection checkbox state, the read-only
  question and `getLocalizedStrFromID` (it returns the English default until localization
  lands). Swift gives `FindOption` to the extract as an immutable value.
- Steps that live in the dialog's command handler (`run_dlgProc`, for example `IDOK` at
  `2107–2175`) stay in Swift and are specified step by step in
  [04-search.md](../spec/04-search.md). They read the fields, update history, override the
  direction, group undo, compose the status line and call the extract.
- The extract grows with the milestones. The `ProcessFindAll` and `ProcessFindInFinder` cases of
  `processRange` (`3602–3704`) arrive in M3b with the Search results panel. Until then they are
  left out, and a marker comment names the lines.

## Rejected: rewrite the search loop in Swift over `NPEEditorView`

This avoids a C++ layer. But it re-derives around 900 lines whose behavior depends on the order
of Scintilla calls (target range, flags, replace delta, the CR/LF guard, the order of wrap and
status). The quirks above would be lost or re-created by hand, and each upstream fix to
`FindReplaceDlg.cpp` would need a manual port. The same reasoning as ADR 0007.

## Rejected: host the extract in NppEngine

It would give the extract Scintilla's direct function, but then NppEngine has to depend on
NppCore for `WcharMbcsConvertor`, and the two targets' `compat/windows.h` shims collide on one
search path. Sending each call as an Objective-C message costs a few nanoseconds; Scintilla's own
work dominates every search.
