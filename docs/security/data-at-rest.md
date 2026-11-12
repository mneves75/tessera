# Data at rest and in transit (SEC-16 owner record)

## What Tessera stores

- **The user's own documents**, at the paths the user chooses, normally keeping the original
  file's permissions. Two open Medium findings are exceptions: a save that has to recreate the
  file drops its ACL (G1), and a mode changed after the file was loaded is replaced by the mode
  read at load (G2). A new file is created as 0666 narrowed by the umask, as any program creates
  one.
- **A staging folder per save** (`.tessera-<uuid>`, 0700, holding one 0600 file), next to the
  document. It is removed at the end of every save. If a save had to set a file aside, the
  folder is kept and the error names it.
- **macOS's preferences file** for the app (0600, managed by the system).
- **Snapshots of unsaved edits:** a 0700 folder of 0600 files (MAC-REST-1). The 0.2.0 app does
  not write them yet.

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
for 0.2.0.

Signed off by the owner (mneves75) on 2026-11-11, in the session that prepared 0.2.0.
