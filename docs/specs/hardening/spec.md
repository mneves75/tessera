# Hardening pass after the 0.2.0 gate

Status: specified 2026-11-11; in progress. Source: the security deploy gate on candidate
`0f3518c` (BLOCK; records in `.scratch/security-gate/2026-11-11-0f3518c/`), the second
verification, and the live checks of 2026-11-11 on the installed build. Approved by the owner on
2026-11-11 ("yes to all": accept A9's literal miss, run the hardening pass).

Every item is test-first: the test is written, seen failing on the current code for the stated
reason, and only then is the code changed. A candidate that a probe disproves is not "fixed": its
record says disproved, with the evidence. A defect that survives two fixes stops the work.

## K1 — Save stays bound to the file that was opened (gate candidate R-01)

Claim to disprove first: after a document is opened, a different local user who controls its
directory entry replaces that entry with a symbolic link to another file the first user can
write; the next Save resolves the link and replaces that other file
(`BufferStore.swift:180-194`, `Buffer.swift:422-440`, `DocumentIO.swift:168-201`). Saving through
a symbolic link that was there when the file was opened is intended and tested
(`EncodingTests`), and must keep working.

If the claim holds: a Save compares the identity of the file the path resolves to now (device and
inode of the resolved target, or its absence) with the identity recorded when the buffer was
loaded or last saved. A different identity is an external change: the save does not write; the
existing external-change question for that buffer is asked (VIEW-EXT-1), and the user decides.
The rule and its Notepad++ difference go in `docs/spec/03-editing.md` under VIEW-EXT-1 as a
Tessera safety addition, and in `12-macos-integration.md` beside MAC-SAVE-2, which already
specifies "ask before saving over a file that changed on disk": check whether MAC-SAVE-2 as
written covers this case and reuse it rather than adding a second rule.

Tests: the symlink-swap case does not write the other file and leaves the buffer dirty; a save
through an unchanged symlink still reaches its target; an ordinary save still works; a file
replaced by an editor-style atomic rename (new inode, same path, same user) follows whatever
MAC-SAVE-2 says.

## K2 — The save's temporary file does not inherit a directory's ACL (gate candidate R-02)

Claim to disprove first: `DocumentIO.writeTemporaryFile` (`DocumentIO.swift:275-308`) creates the
temporary file 0600, but in a directory with an inheritable read ACL the file carries that ACL,
so its bytes are readable by others until the replacement.

If the claim holds: the temporary file's ACL is cleared right after creation, before any byte is
written (`acl_set_fd` with an empty ACL, or the equivalent), and the test creates a directory
with an inheritable ACL entry and reads the temporary file's ACL at the moment the bytes are
synced. The final file's permissions and ACL stay what the replacement gives them today (the
original's): say what happens to them in the report.

## K3 — Tabs and the "+" button have accessible labels (live defect)

On the installed build the tab elements expose `AXSelected` and a `Close` action but no label
(`AXDescription` and `AXTitle` absent), and the "+" button exposes only `AXHelp`. MAC-CHROME-1
requires a tab to read as its name, then "edited" and "read-only". The existing test checks the
label's text, not that the hosted view exposes it.

Fix the exposure, and add a test that hosts the window offscreen and reads the tab bar's
accessibility children through AppKit's own accessibility API in process
(`accessibilityChildren()`, `accessibilityLabel()`, `isAccessibilitySelected()`): each tab's
label is its name with ", edited" and ", read-only" when they apply, the active tab is selected,
and the "+" button's label is "New". The test fails on the current code.

Outcome (2026-11-11): disproved. In process, and live on the installed build of `b018da2` read by
an outside AX client that sets `AXEnhancedUserInterface` as VoiceOver does, each tab's
`AXDescription` is its name, the active tab is `AXSelected`, and "+" reads "New". The earlier live
read did not set that attribute. `TabBarTests` keeps the in-process check as a regression test.

## K4 — A Developer ID build has the hardened runtime (SEC-17, part)

`build.sh` signs with `codesign --force --sign "$TESSERA_SIGN_IDENTITY"`. With an identity set it
adds `--options runtime --timestamp`; the ad hoc path is unchanged. The signing arguments are
built in one place that a dry run can print (`./build.sh --print-sign-args`, which builds nothing
and prints the arguments for the current environment), and a test in `Tests/` runs that mode with
and without the variable. The sandbox decision is recorded in an ADR: the app is not sandboxed,
because an editor opens any path the user names and Notepad++'s settings tree lives outside a
container; hardened runtime with no entitlements is the baseline. Notarization needs the owner's
credential and stays a release step.

## K5 — Hostile-input testing exists (SEC-11)

Two libFuzzer harnesses under AddressSanitizer and UndefinedBehaviorSanitizer, built by a script
in `tools/` into a git-ignored directory, never part of `swift build` or the app:

1. the loader: bytes into `NPCEncoding`'s load entry point with each default code page, then
   language detection on the same bytes;
2. the lexers: bytes into a Scintilla document, then every Lexilla lexer the language table names,
   styled to the end.

A seed corpus from the encoding test fixtures. `tools/fuzz.sh <seconds>` runs both for a budget
and exits non-zero on any sanitizer report. The record of a run (budget, executions, reports)
goes in the verification record. A crash found is a finding: reduce it, report it, and fix it
test-first only if it is in first-party code; a crash in a pristine vendored file is reported and
not patched.

## K6 — Advisories for vendored components are queried (SEC-13)

`tools/check-advisories.sh` queries OSV for each component and version pinned in `upstream.lock`
(Scintilla, Lexilla, Boost.Regex, pugixml, uchardet, Notepad++), prints what it queried and the
result per component, and exits 1 on a hit and 2 on a request that failed. It sends only public
package names, versions and upstream commits. A component OSV does not index (uchardet as vendored
by Notepad++, possibly Scintilla and Lexilla) is printed `NOT COVERED` with the reason and does
not fail the run; each such gap is listed under SEC-13 in the gate record (owner, 2026-11-11).

## Needs the owner (not in this pass)

`SECURITY.md` with a contact (SEC-20); the statement on secrets (SEC-12); an incident runbook
(SEC-21); a notarization credential. Without them, or a named waiver for each, the production
gate still blocks.
