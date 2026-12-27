# K9: a kept deletion is recreated owner-only (G1, G2)

> Moved from `archive/swift/docs/specs/hardening/` in 0.6.0, when the archived Swift build was removed.
> The Swift files it names (`Sources/…`, `Tests/…`) are no longer in the repository.

Ticket for 0.2.1. Source: gate acceptance on `cdcedfb`,
`.scratch/security-gate/2026-11-11-cdcedfb/acceptance/verdict.md`, findings G1 and G2 (both
confirmed Medium).

## Problem

When the file a buffer was bound to disappears (someone renamed it away) and the user keeps the
buffer and saves, `DocumentIO` recreates the file. It applies `FilePermissions` (mode and group)
that were cached when the file was last read or written (`DocumentIO.swift:470-495`,
`keepPermissions`). That cache is incomplete and can be stale:

- **G1:** the original's ACL is not kept. A deny entry that kept another local user out is lost,
  and the recreated 0644 file is readable by that user.
- **G2:** a `chmod 0600` made after the file was loaded is not seen. The save republishes the
  cached, wider 0644.

The moved-away file can't be read at save time, so no amount of polling recovers its current
policy.

## Rule

A kept deletion is recreated **owner-only**:

- **Mode:** the cached mode narrowed to the owner's bits, `previous.mode & 0o700`. A 0644 file
  comes back as 0600, a 0755 script as 0700.
- **Group:** not restored. The staged file keeps the folder's group, as a new file would. With the
  group and other bits cleared, the group grants nothing.
- **ACL:** none. The staged file's inherited ACL is already cleared (K2), and nothing is restored.

The rule: renaming a file away gives no one access to its next version. The user's own access is
unchanged, and they can widen the mode again themselves. A genuinely new file (Save As onto no
file, a first save) still gets `0666 & ~umask`. A save that replaces an existing file still copies
that file's metadata (`copyMetadata`).

## Changes

1. `Sources/EditorKit/DocumentIO.swift`: in the kept-deletion branch (`previous != nil`, no
   original), apply `previous.mode & 0o700` with `fchmod` and skip the group change. Keep
   `keepPermissions` as it is for `copyMetadata`. Update the comments citing K8/N6 so they state
   the K9 rule.
2. `Sources/EditorKit/Buffer.swift`: update the comment at the deletion branch of
   `checkFileState` ("recreates the file with the permissions it last had").
3. Tests in `Tests/EditorKitTests/SaveBindingTests.swift`, written first; each must fail on the
   current code:
   - Replace `aKeptDeletionComesBackWithItsPreviousMode(0o600, 0o660)` with arguments and
     expectations for the new rule: 0600 → 0600, 0660 → 0600, 0644 → 0600, 0755 → 0700, 0640 → 0600
     (a 0400 file opens read-only, so it cannot be edited and saved).
   - Replace `aKeptDeletionComesBackInItsGroup`: a 0640 file in a non-folder group comes back
     0600 in the folder's group, and the `.group` step hook is never called on that path.
   - **G2:** load a 0644 file, `chmod 0600`, rename it away, keep, save: the recreated file is
     0600.
   - **G1:** load a 0644 file carrying a deny ACE for another principal (use
     `acl_from_text`/`acl_set_file` with the built-in `nobody` user, as the acceptance fixture
     did; skip with a recorded reason if the volume answers ENOTSUP), rename it away, keep, save:
     the recreated file is 0600 and has no ACL entries that grant anyone else access. Assert the
     mode, which is what denies the other principal.
4. `docs/spec/03-editing.md` VIEW-EXT-1:
   - Rewrite the kept-deletion bullet ("A kept deletion is recreated with the permission bits and
     group...") to state the K9 rule.
   - Replace the "Limits" bullet about a kept deletion's ACL with what remains: the recreated file
     does not get back the original's group access, ACL grants, extended attributes or flags, by
     design.
   - Cite hardening K9 and G1/G2.

Not in scope: `copyMetadata`, the swap path, N4/F6/F7, any UI change.

## Done when

- The new and changed tests fail on `dcd6462` and pass with the change. Record both runs.
- `swift build --scratch-path ~/Library/Developer/Tessera/build` and
  `swift test --scratch-path ~/Library/Developer/Tessera/test-build` pass in full: all package
  and app tests, no new warnings in the changed files.
- The vendored-file hash checks in `AGENTS.md` pass.
- No change outside the files listed above.
