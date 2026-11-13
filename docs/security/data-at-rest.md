# Data at rest and in transit (SEC-16 owner record)

## What Tessera stores

- **The user's own documents**, at the paths the user chooses. A save that replaces a file keeps
  its permission bits, ACL and extended attributes, and its group where the user belongs to it
  (otherwise only the owner's bits stay). A file that disappeared while open and is
  saved again comes back owner-only: the owner's bits of its last mode, no ACL (0.2.1, hardening
  K9). A new file is created as 0666 narrowed by the umask, as any program creates one.
- **A staging folder per save** (`.tessera-<uuid>`, 0700, holding one file: 0600, or 0666
  narrowed by the umask for a new document), next to the
  document. It is removed at the end of a save. If a save had to set a file aside, the folder is
  kept and the error names it. A save that fails after staging on a file whose ACL denies the
  user `delete` can also leave the folder behind, and that error does not name it (0.2.1 gate
  note H-5).
- **macOS's preferences file** for the app (0600, managed by the system).
- **Snapshots of unsaved edits:** a 0700 folder of 0600 files (MAC-REST-1). The app does not
  write them yet.

## In transit

Not applicable: the app opens no network connection. Data leaves the app only through the
system's own channels when the user asks: the clipboard, drag and drop, and the open and save
panels.

## Encryption at rest

Tessera does not encrypt documents itself. Like TextEdit and Notepad++, it relies on the
platform: FileVault full-disk encryption and the per-user home folder (`~/Library` is 0700).
Users should keep FileVault on.

## Decision

The owner judges that file permissions plus FileVault are enough for a text editor that stores
the user's own documents where the user puts them. Application-level encryption is out of scope
for 0.2.0, 0.2.1 and 0.2.2.

Signed off by the owner (mneves75) on 2026-11-11, in the session that prepared 0.2.0.
Re-signed by the owner for 0.2.1 on 2026-11-12, accepting the text as edited that day.
Re-signed by the owner for 0.2.2 on 2026-11-13, accepting the text as it stands at tag `v0.2.2`
(sha256 `45e5e8a15bbdb90b39f7d850f7b99fa7afadc33e9958782e887e285f365c40c4` of the file at that tag).
