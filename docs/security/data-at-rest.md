# Data at rest and in transit (SEC-16 owner record)

## What Tessera stores

- **The user's own documents**, at the paths the user chooses. A save that replaces a file keeps
  its permission bits, ACL and extended attributes, and its group where the user belongs to it
  (otherwise only the owner's bits stay). A file that disappeared while open and is saved again
  comes back owner-only: the owner's bits of its last mode, no ACL (hardening K9). A new file is
  created as 0666 narrowed by the umask, as any program creates one
  (`crates/safe_save/src/lib.rs:674-700`; MAC-REST-1 in `docs/spec/12-macos-integration.md`).
- **A staging folder per save** (`.tessera-<uuid>`, 0700, this user's, holding one file: 0600, or
  0666 narrowed by the umask for a new document), next to the document. It is removed at the end
  of a save. If a save had to set a file aside, the folder is kept and the error names it
  (`crates/safe_save/src/lib.rs:683-692`, `:865`; ENC-EX-3 and VIEW-EXT-1 in
  `docs/spec/03-editing.md`).
- **Notepad++'s settings tree**: `config.xml`, `session.xml`, `shortcuts.xml`, `langs.xml`,
  `stylers.xml`, `themes/` and the user-defined languages, in
  `~/Library/Application Support/Tessera/`, or in the folder `-settingsDir=` names. Every read and
  write goes through the settings door of `safe_save`. `config.xml` writes and `shortcuts.xml`
  seeding and writes use private `0600` mode with an empty ACL (existing files written by earlier
  builds retain their prior mode until rewritten); the other settings files follow the umask and
  hold paths, positions and settings, not document text (`docs/spec/01-architecture.md`, "Settings
  location"; MAC-REST-1).
- **Session snapshots and the periodic backup of unsaved text**, in `<settings>/backup/`: the
  folder exactly 0700 and every file in it exactly 0600, whatever the umask. Snapshot mode is off
  by default (CFG-DEV-6) (`docs/spec/02-formats/session.md:12`, `:154`, `:263-268`; MAC-REST-1).
- **Discarded untitled documents**, in `<settings>/rescued/`. The settings door creates the
  directory with mode 0700 and stores UTF-8 payloads in 0600 files. The default retention is
  seven days, with expiry checked at launch. The Tessera Preferences page controls capture
  and retention. Rescue payloads are outside Notepad++'s session and backup files
  ([MAC-RESCUE-1](../spec/12-macos-integration.md#mac-rescue-1--keep-discarded-untitled-text-for-a-while-m7)).
- **Untitled documents saved at quit**, in the folder Preferences › Default Directory names, else
  `~/Documents/Tessera`: ordinary files with Save As's mode (0644 under umask 0022, and 0755 for a
  folder it makes), kept until the user deletes them. An existing folder keeps its permissions, so
  other users may read the files where the folders above and the mode let them.
  macOS syncs `~/Documents` to iCloud when the user turned that on. The Tessera Preferences page
  turns this off
  ([MAC-QUIT-1](../spec/12-macos-integration.md#mac-quit-1--save-untitled-documents-at-quit)).
- **Backup on save** (Preferences > Backup, Simple or Verbose), as `<name>.bak` beside the file,
  in `nppBackup` under the file's folder, or in the folder the preference names. The copy takes
  the source's ACL, mode and group, never the umask's; a missing folder is made owner-only
  (`safe_save::write_atomically_with_backup`; FILE-BACKUP-1 in
  `docs/spec/03-editing.md`).
- **Zed's own state**: an SQLite database of open tabs and window bounds, Zed's settings and
  keymap, in `~/Library/Application Support/Tessera/zed/`. The user's own Zed folders are never
  read or written (`docs/spec/01-architecture.md`, "Settings location"; `vendor/zed/paths`,
  `docs/spec/portability-ledger.csv`; ADR 0011).
- **An enabled plugin's private copy** in `~/Library/Application Support/Tessera/zed/plugins/<name>`
  (0700, this user's), made at Enable and hashed, deleted at Disable; the record of enabled
  plugins in `plugins/Config/tessera-enabled.json` under the settings tree's default folder
  (`docs/adr/0020-out-of-process-plugins.md`, Decision).
- **pi's agent folder for AI agent mode**, `~/Library/Application Support/Tessera/zed/pi/agent`:
  set to 0700 at each start; Tessera's `settings.json` rewritten there at each start, 0600;
  `auth.json` a link to the user's own pi login file, never a copy
  (`docs/adr/0021-agent-cli-and-agent-mode.md`, "AI agent mode").
- **The key that signs `shortcuts.xml`**: 32 random bytes in one generic item of the login
  Keychain per settings folder, created on first use and read on the first macro or Run command,
  never at launch (`docs/adr/0019-run-processes-and-keychain-key.md`, "Keychain key").
- **The command-line socket**, `tessera-cli.sock` in the per-user temporary folder: the folder
  must be the user's and 0700, the socket is 0600 from the moment it exists, and both ends check
  the peer's uid (`docs/adr/0021-agent-cli-and-agent-mode.md`, "Agent CLI").
- **Log lines** go to the process's standard error (`env_logger`, `crates/tessera/src/main.rs`
  `main`); Tessera writes no log file of its own. A Run command contributes its exit status and
  output byte counts (`crates/tessera/src/commands/run.rs`, `System::spawn`); pi's stderr appears
  only as a byte count and a shape, never as text (`pi_rpc::redact`; ADR 0021). Zed creates its
  telemetry log, `logs/telemetry.log` under Zed's state folder, at every launch; Tessera's
  settings turn Zed's diagnostics and metrics off (`TESSERA_SETTINGS` in
  `crates/tessera/src/main.rs`).
- **Plugin permission history** goes to the local macOS unified log. It records the time,
  Tessera process, user ID, percent-encoded plugin folder name, run ID, action and count.
  The record omits document paths and content. macOS manages the storage quota and purges
  older records.
- **Shortcuts activity** also goes to the local macOS unified log. Successful Get and Set Front
  Document Text actions each record the action, the Shortcuts source, the authenticated local
  device boundary and the success outcome. The system log supplies the time and process.
  These records omit document paths and text.
- **macOS's preferences file** for the app (managed by the system), which holds the Spotlight,
  save-warning and rescue settings. These setting values contain no document text (MAC-PREF-1).
- **Spotlight**: nothing by default. When that setting is on, the system index gets the path and
  name of each file the user opens, never its contents
  (`docs/adr/0021-agent-cli-and-agent-mode.md`, "Spotlight").

## In transit

Tessera makes no network connection of its own, but an AI request sends text to the model
provider the user set up in pi.

- Tessera itself opens no connection: its HTTP client refuses every request, and no socket was
  open in the first 40 seconds of a launch (`README.md`: "Nothing reaches the network unless you
  ask pi or open a link"; ADR 0011).
- When the user sends an AI request, pi, a separate program the user installs, sends the prompt
  and the text Tessera gave it to the provider. In chat mode that is the context the user chose:
  the selection, or the document when nothing is selected. In agent mode (off by default, per
  request) it is also whatever open document text the model reads through Tessera's four tools
  (`docs/adr/0012-pi-over-rpc.md`, `docs/adr/0021-agent-cli-and-agent-mode.md`).
- A link the user opens goes to the system's handler for its scheme (CFG-DEV-8,
  `crates/tessera/src/links.rs:1-6`).
- The clipboard, drag and drop, and the open and save panels, when the user uses them.
- **Find** publishes the active query to the shared macOS Find pasteboard when a search command
  uses it or when a command seeds Find with selected text or the word at the caret. Other apps
  can read that query from the Find pasteboard (`crates/tessera/src/find_window.rs`).
- **Shortcuts** receives the current foreground document's text when an explicit, locally
  authenticated Get Front Document Text action succeeds. Set Front Document Text edits the
  foreground buffer without saving it. The text-only actions transform the input passed by
  the shortcut. Tessera creates no text exchange file or network connection for these actions.
  The shortcut can pass its outputs to subsequent actions the user configured
  ([MAC-INT-1](../spec/12-macos-integration.md#mac-int-1--shortcuts-actions-m9)).

## Encryption at rest

Tessera does not encrypt documents itself. Like TextEdit and Notepad++, it relies on the
platform: FileVault full-disk encryption and the per-user home folder (`~/Library` is 0700).
Users should keep FileVault on.

## Decision

The owner judges that file permissions plus FileVault are enough for a text editor that stores
the user's own documents where the user puts them. Application-level encryption is out of scope
for 0.2.0, 0.2.1, 0.2.2 and 0.4.0. Text sent in an AI request is protected by the transport and
the terms of the provider the user set up in pi, not by Tessera.

Signed off by the owner (mneves75) on 2026-11-11, in the session that prepared 0.2.0.
Re-signed by the owner for 0.2.1 on 2026-11-12, accepting the text as edited that day.
Re-signed by the owner for 0.2.2 on 2026-11-13, accepting the text as it stands at tag `v0.2.2`
(sha256 `45e5e8a15bbdb90b39f7d850f7b99fa7afadc33e9958782e887e285f365c40c4` of the file at that tag).

The owner approved the 0.4.0 Rust text for the release on his Mac on 2026-11-21. The reviewed
text had SHA-256 `d77222764df15b06025e3167d08dfb528d563e2aa10b6d87376a9507b633ee3e`.
The Run diagnostics and plugin permission history descriptions above were amended after that
approval.
