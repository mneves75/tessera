# K10: the original's ACL is on the staged file before its bytes (N4)

> Moved from `archive/swift/docs/specs/hardening/` in 0.6.0, when the archived Swift build was removed.
> The Swift files it names (`Sources/…`, `Tests/…`) are no longer in the repository.

Ticket for 0.2.1. Source: N4, needs-validation at the 0.2.0 gate. The 0.2.1 gate narrowed it to
one fact: does macOS enforce ACLs on a volume that ignores ownership? A disk image mounted
`noowners` (2026-11-12) answered yes: a `deny read` entry for the reading user refused the read.

## Problem

On a volume that ignores ownership (`MNT_IGNORE_OWNERSHIP`), every user counts as the owner, so
neither the 0700 staging directory nor a 0600 mode keeps anyone out. Only an ACL can. The save
writes the new bytes into a staged file whose ACL it has just cleared (K2), then copies the
original's ACL in `copyMetadata`. Until then, a user whom the original's ACL denies can read the
staged bytes.

## Rule

When a save replaces a file, the original's ACL is set on the staged file right after the
inherited ACL is cleared and before any byte is written. `copyMetadata` no longer copies the ACL.

Writing through the descriptor that is already open is not checked against the new ACL, so an ACL
that denies the owner only `append` doesn't stop the save. A file whose ACL denies the owner
`write` is read-only to Tessera, as before K10: the writability check that runs before staging
refuses the save and offers Save As. (Corrected 2026-11-12 after verification round 7, by the
owner's ruling that the earlier sentence was a spec error.) The other metadata (extended attributes,
group, mode, flags, creation date) is still copied after the write.

A kept deletion (K9) has no original to copy from. On a volume that ignores ownership, its
recreated file has neither mode nor ACL protection. This is recorded under VIEW-EXT-1 "Limits",
beside the existing limit for such volumes.

## Changes

1. `Sources/EditorKit/DocumentIO.swift`: move the ACL copy out of `copyMetadata` into the write
   path, after `clearInheritedACL` and before `writeAll`, only when `original >= 0`. Keep the
   ENOENT/ENOTSUP handling.
2. `Tests/EditorKitTests/SaveBindingTests.swift`, written first and failing on the current code:
   a 0644 file carrying a `deny read` entry for `nobody` is saved. At the `.staged` step (bytes
   written, metadata not yet copied), the staged file already carries one ACL entry. After the
   save, the file keeps the entry. Skip with a recorded reason on ENOTSUP.
3. `docs/spec/03-editing.md` VIEW-EXT-1: state the order (ACL before bytes), and add the kept
   deletion on an ownership-ignoring volume to the limit for such volumes. Cite K10 and N4.

## Done when

- The new test fails on the current code and passes with the change.
- The full suite passes.
- Both vendored-file hash checks pass.
