# Hardening pass after the 0.2.0 gate

> Moved from `archive/swift/docs/specs/hardening/` in 0.6.0, when the archived Swift build was removed.
> The Swift files it names (`Sources/…`, `Tests/…`) are no longer in the repository.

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

## K7 — A save writer that cannot be raced (owner, 2026-11-11: "rewrite the writer")

Source: Codex's adversarial review of `f23b2bb`, `c671dd6` and `c140362`
(`.scratch/security-gate/2026-11-11-hardening/codex-save-binding-review.md`). It traced five ways a
local user who controls the document's directory can still redirect or read a save by racing it.
Path-based checks around `replaceItemAt` cannot close them, because that call resolves the path
again. Writing in place would drop ENC-EX-3's atomic save. The writer is rebuilt around directory
descriptors and an atomic swap that is verified after the fact.

Design (in `DocumentIO`, still the only writer; callers keep one entry point):

1. **Binding from the descriptor that read or wrote the bytes.**
   - Load and reload open the file, read it, and `fstat` that same descriptor. The binding is that
     device and inode.
   - Save takes the binding from the new file's own descriptor.
   - No later path probe sets a binding.
   - Session restore binds the same way, or `.unknown` when it read no file.
2. **Resolve once.** At Save, the path is resolved once to a real directory and a final name. A link
   present at load is still followed (ENC-SAVE-1). The directory is opened
   `O_DIRECTORY | O_CLOEXEC`, and from then on everything goes through that descriptor
   (`openat`, `fstatat` with `AT_SYMLINK_NOFOLLOW`, `mkdirat`, `renameatx_np`, `unlinkat`).
3. **Private staging.**
   - `mkdirat(dir, ".tessera-<uuid>", 0700)`, opened with `O_DIRECTORY | O_NOFOLLOW`.
   - `fstat` confirms it is a directory owned by this user, and its ACL is cleared before anything
     is created inside it.
   - The temporary file is `openat(stage, "doc", O_CREAT | O_EXCL | O_NOFOLLOW | O_WRONLY | O_CLOEXEC, 0600)`,
     with its ACL cleared, written, and fsynced.
   - Nobody else can look up a name inside the staging directory. This closes the early reader and
     the substituted temporary entry.
4. **Metadata.**
   - The original is opened with `openat(dir, name, O_RDONLY | O_NOFOLLOW)`, and its `fstat` must
     equal the binding (no follow at this step: a link here was not there at load). A mismatch is
     `fileChangedOnDisk`.
   - Mode, ACL, extended attributes and flags are copied from that descriptor to the temporary one
     (`fcopyfile` with the metadata flags). The creation date is kept, as `replaceItemAt` kept it.
   - The tests in `EncodingTests` that pin metadata keep passing.
5. **Atomic swap, verified, undone on mismatch.**
   - `renameatx_np(stage, "doc", dir, name, RENAME_SWAP)`.
   - Then `fstatat(stage, "doc", AT_SYMLINK_NOFOLLOW)`, which is now the entry that was swapped out,
     must equal the binding.
   - If it does not, swap back at once with the same call and throw `fileChangedOnDisk`. Nothing the
     racer put there is lost, and the document is not marked saved.
   - On success, unlink the old file from the staging directory and remove the staging directory.
   - Every failure path removes the staging directory.
6. **No file at the name** (a new file, or a kept deletion):
   - `renameatx_np(..., RENAME_EXCL)`. If an entry appeared, that is `fileChangedOnDisk`.
   - The umask applies as a plain create would (ENC-EX-3's current new-file rule).
7. **Volumes without swap support** (`renameatx_np` answers ENOTSUP, e.g. FAT/ExFAT, some network
   volumes):
   - Re-check with `fstatat` on the descriptor, then `renameat`.
   - This keeps a small window. It is written down in VIEW-EXT-1's limits and tested through an
     injected ENOTSUP.
8. **Save As and Save a Copy As.**
   - When the panel returns, the destination's binding is taken: the file there, with no follow
     beyond what the panel resolved, or "absent".
   - The same writer enforces it, so a swap after approval is `fileChangedOnDisk`.
   - The app reports that as a failed save; nothing new is asked.
9. **Free space, read-only and directory refusals, and error types stay as they are.**
   `beforeWriting` and the path-based second check go away, replaced by step 5.

Tests, each failing first on the current writer:
- target swapped, then restored before the write (finding 1);
- the temporary entry replaced (finding 2: show the staging directory cannot be entered by name);
- an ACL reader (finding 3: a file inside a 0700 staging directory with a cleared ACL cannot be
  opened by path; prove it with a second process or `access` under a different identity if
  available, otherwise by the directory's mode and ACL at the moment of writing);
- identity taken from the reading descriptor (finding 4: a swap between read and probe no longer
  rebinds);
- Save As destination swapped after approval (finding 5);
- swap mismatch undone: the racer's file is intact and the buffer is dirty;
- the ENOTSUP fallback.

Every existing `EncodingTests`, `SaveBindingTests`, `SaveBlockTests` and app test still passes.
Races are driven through injected hooks at each step (one seam: an optional closure called with a
step name), not by timing.

### K7.1 — Correction after the review of `18bb78d` (K7's second and last fix)

Source: `.scratch/security-gate/2026-11-11-hardening/codex-k7-review-18bb78d.md`, plus the
automated review of the same commit. Earlier findings 1–4 are closed. These are not:

1. **Folder identity (F1).**
   - A file binding records the folder's device and inode as well as the file's.
   - Load opens the parent with `O_DIRECTORY | O_NOFOLLOW_ANY` and the file with `openat` from it,
     and both identities come from those descriptors.
   - Save opens the resolved folder with `O_NOFOLLOW_ANY` and compares its `fstat` with the
     binding before anything else.
   - A Save onto nothing, Save As, or a kept deletion records the folder identity too. For Save As,
     that is when the panel returns.
   - A mismatch is `fileChangedOnDisk`.
   - The save writes to the folder recorded at load, after a symlink at load is resolved
     (ENC-SAVE-1 unchanged).
2. **Never delete what is not proven ours (F2, F3, F7).**
   - The staging directory must be empty when opened (no entry besides `.` and `..`), or the save
     fails before anything else changes there.
   - Cleanup unlinks `doc` only when its `fstatat` identity equals the staged file's.
   - After an undone swap, if `doc` is not the staged file, it is kept, together with the staging
     directory. The thrown error names that path, so the user can recover it. Add a
     `DocumentIOError` case or a field for this.
   - Directory removal stays as it is (F7 is Low): record it in VIEW-EXT-1's limits.
3. **Fail closed on capture (F4).**
   - `FileBinding.destination` and any other capture distinguish ENOENT (`absent`) from every other
     error.
   - Any other error refuses the Save As or copy with a reported error. It never becomes `unknown`.
   - Snapshot restore binds to what the path names at restore. Any probe error binds `absent`, so a
     file found later is a change.
   - `.unknown` remains only where no file was read and no path was named (tests).
4. **Group (F5).**
   - When `fchown` cannot keep the original's group (EPERM), the staged file's group permission
     bits are cleared before publication.
   - A test injects the EPERM through the existing step seam, or a narrow seam on the chown call.
5. **F6** (ENOTSUP fallback window) stays a documented residual: VIEW-EXT-1 already says so.

Tests, each failing first:
- parent folder swapped to one holding a hard link to the bound file;
- Save As to a new name, parent swapped after the panel returned;
- a staging-name substitution with a non-empty owner directory (nothing in it is deleted);
- rollback after a second change (the original survives and its kept path is in the error);
- a Save As capture that fails with EACCES (refused);
- snapshot restore onto a path that now names another file (Save asks instead of writing);
- group refusal (no group bits on the published file).

All existing tests still pass.

### K7.2 — Targeted round after the review of `9feefe4` (owner, 2026-11-11)

Source: `.scratch/security-gate/2026-11-11-hardening/codex-k71-review-9feefe4.md`. The owner
approved one more round past the two-fix rule. After one more independent review, anything still
open is recorded as residual risk without asking again.

1. **N1: bind the name.**
   - A file binding also records the resolved final name: what `realpath` gave at load, or at the
     last save, inside the bound folder.
   - At Save, a resolved name different from the bound one is `fileChangedOnDisk`.
   - The same applies to a Save As or copy destination captured when the panel returns.
   - A symlink present at load keeps working, because its resolved name is the one recorded.
   - Test: in the same folder, a hard link `q` to the bound file, then `p` swapped for a link to
     `q` and restored before the comparison. Drive it through the step seam.
2. **N2: owner-only on group refusal.**
   - When the original's group cannot be kept (EPERM, ENOTSUP), the published mode is
     `original & 0o700`: group and other bits are both cleared.
   - Test: an original of 0604 publishes as 0600 on a refusal.
3. **N3: create the missing file exclusively.**
   - The "Create it?" route (`Workspace.swift` ~529-540) creates the file with
     `O_CREAT | O_EXCL | O_NOFOLLOW` through the writer's folder helper, not with
     `FileManager.createFile`.
   - An entry that appeared during the prompt is not touched. The file is then opened as an
     ordinary existing file, by the normal open path, so its bytes are shown and nothing is
     truncated.
   - Test: an entry planted between the probe and the answer survives with its bytes.
4. **N4: volumes that ignore ownership.**
   - Before staging, `fstatfs` on the folder descriptor. If `MNT_IGNORE_OWNERSHIP` is set (check
     the SDK's `sys/mount.h`), the save uses the ENOTSUP path (checked `renameat`, F6's documented
     window), because the private staging directory gives no isolation there.
   - VIEW-EXT-1's limits say so.
   - Test: the volume check, injected through the seam.

Each test fails first. All existing tests still pass.

## K8 — Correction after the third verification and the gate's acceptance (candidate `ce78552`)

This is the one correction `mneves-verify` allows. Sources:
- `.scratch/verify-20261111-r3/verdict.md`: FAIL on A1 and A7, BLOCKED on H7;
- `.scratch/security-gate/2026-11-11-ce78552/acceptance/verdict.md`: N6 confirmed Medium, SEC-16
  unsupported;
- the gate report's H-14.

A7 is settled by the owner's ruling on X4. A1 did not reproduce in 17 launches (0.5–0.8 s each, at
load 46); the main session times the first launch after the next install.

1. **H7: `init.sh` runs where a verifier can run it.**
   - `TESSERA_BUILD_ROOT` replaces `~/Library/Developer/Tessera` for every SwiftPM scratch path,
     defaulting to the current one.
   - `--json <path>` writes the results somewhere other than `tests.json`, which stays the
     default.
   - SwiftPM gets `--disable-sandbox` only when `TESSERA_SWIFTPM_NO_SANDBOX=1`.
   - `--app` refuses to run when `TESSERA_BUILD_ROOT` is set, because it installs outside any
     sandbox.
   - `BuildScriptTests`, or a new test beside it, pins the dry behaviour: a `--print-plan` mode that
     lists the commands it would run with their paths, and builds nothing.
2. **N6: a kept deletion comes back with its previous mode.**
   - The buffer keeps the permission bits of the file it last read or wrote, from the same
     descriptor `fstat`.
   - A kept deletion is recreated with those bits. Only a genuinely new file uses 0666 narrowed by
     the umask.
   - Test: a 0600 file renamed away, Keep, then Save, recreates it as 0600 under umask 022.
3. **N5: the bound name is compared as bytes**, not as a Swift `String`.
   - Test: two spellings that are canonically equivalent but differ in bytes are a change. Drive it
     with injected names if the volume normalizes.
4. **H-14: a save that kept a file aside also asks VIEW-EXT-1's question**, as
   `fileChangedOnDisk` does. The error that names the kept path is still reported.
   - Test in `PromptGateTests`.
5. **SEC-16: data at rest.**
   - Find every file and folder the app itself creates: the settings folder, `session.xml`, the
     snapshot payloads, and anything else (grep `Session.swift`, `SnapshotStore`, `FileManager`
     calls).
   - Report the modes they get.
   - A folder holding document text (snapshots) must be 0700 and its files 0600, whatever the umask.
     If they are not, fix it test-first.
   - Record the result in `docs/spec/12-macos-integration.md` (or the chapter that owns the
     settings folder) as the data-at-rest rule, with its evidence.

Each change is test-first. Then comes one fresh, full re-verify and a fresh gate.

## Needs the owner (not in this pass)

`SECURITY.md` with a contact (SEC-20); the statement on secrets (SEC-12); an incident runbook
(SEC-21); a notarization credential. Without them, or a named waiver for each, the production
gate still blocks.
