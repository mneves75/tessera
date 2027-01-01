# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

## Unreleased

### Tessera on iPhone and iPad — 1.0.0 (13)

- Fixed a permissions error on physical devices that could prevent New Text File from
  opening the editor or stop an edited document from saving.

### Tessera on iPhone and iPad — 1.0.0 (12)

- On iPhone, the Undo and Redo button shows its icon and has a VoiceOver name. It was blank.
- On iPhone, the status bar shows the whole encoding and line-ending button instead of cutting it
  off. Line and size counts are in the Document Inspector.
- The status bar follows the cursor after Find, Replace All and Go to Line. It kept the old line and
  column.

## 1.0.0-beta.3 — 2026-12-31

### Tessera on iPhone and iPad — 1.0.0 (11)

- Save Now and ⌘S ignore repeated requests while a manual save is running. When a save
  fails without a document-specific error, the editor offers a retry.
- Find, Replace All, line operations and Done reserve space for progress. Quick actions
  finish without flashing a spinner. Replace All reports discarded results when text changes.
- Buttons keep their touch targets during presses. Reduce Motion turns off scaling.
  Status messages stay visible while hovered or focused, and a successful replacement
  gives light tactile feedback on supported devices.
- The app's bundle ID is now `com.mvneves.tessera`; `com.tessera.ios` belongs to another developer
  team. iOS installs it beside a build with the old ID.
- The app now carries a privacy manifest: no tracking, no collected data, and file timestamps read
  only for the documents you open.

### Dependencies

- `tiny_http` 0.12.2, `zbus` 5.19.2 and `zvariant` 5.15.2 fix the security advisories published on
  2026-12-29. One is left, in the `zbus` 6.9.0 that only Agents Notes for Linux uses
  ([triage](docs/security/dependency-advisories.md)).

## 1.0.0-beta.2 — 2026-12-28

### Tessera

- **Quitting saves untitled documents.** Each one with text becomes a file in `Documents/Tessera`, or
  in the folder chosen in **Preferences › Default Directory**, and the next launch reopens it when
  Tessera remembers the session. Tessera never replaces a file already there, and asks about a
  document it cannot save. Changed files that have a path are still asked about. **Preferences ›
  Tessera** turns this off.

### Agents Notes

- **Linux:** a sandboxed agent no longer reaches the abstract Unix sockets of other programs. This
  needs Linux 6.12 or later with Landlock turned on; without it the agent runs as before and the log
  says so. With it, agents need a `bwrap` that works without setuid.

## 1.0.0-beta.1 — 2026-12-27

The first public beta of **Tessera** (a macOS editor compatible with Notepad++ v8.9.9), **Agents
Notes** (Markdown notes for macOS and Linux) and their iPhone and iPad companions, **TesseraIOS** and
**AgentNotesIOS**. It is built on Zed 1.33.0 and Rust 1.100.0.

This entry replaces those of the development builds 1.0.0-beta.7 to 1.0.0-beta.13. Measurements and
design notes keep the numbers of the builds they were made on.

### Tessera

- **Notepad++ compatibility:** 478 of the 480 main-menu commands, and Notepad++'s own formats for
  settings, languages, styles, shortcuts, sessions and user-defined languages.
- **Files:** a save replaces the file in one step and checks first whether another program changed
  it. Code pages, encoding detection and mixed line endings are kept byte for byte.
- **Editing and search:** Find, Replace, Mark, and Find in Files and Projects, all with Boost regular
  expressions; plain incremental search; 81 lexers, brace and tag matching, auto-completion and
  macros.
- **Panels:** Function List, Document List, Document Map, Folder as Workspace, Project Panels,
  Clipboard History and Character Panel.
- **macOS:** a command-line tool, Quick Look previews, Services, Shortcuts actions and the text tools
  under `Tools › Tessera`. Plugins run in their own sandboxed process.
- **Saved macros and Run commands** run only from a `shortcuts.xml` that Tessera signed, or from the
  one it ships. If Tessera cannot sign your file, saving and **Validate shortcuts.xml** say why.
- **AI is off until you ask:** `pi` starts on the first request, and Codex and Gemini agents run in a
  sandbox over a copy of your files.

### Agents Notes

- A vault of Markdown files with search, wikilinks, tasks, version history and an undoable Trash.
- Live preview with tables, callouts and math, and export to HTML, PDF and PNG. HTML exports load
  nothing from the network.
- Import from Apple Notes on macOS. An imported note that appears to hold a secret is kept from
  agents.
- Sandboxed agents read a copy of the vault and propose changes you apply or undo.

### iPhone and iPad

- **TesseraIOS** edits text files in place, with Boost find and replace and a document inspector.
- **AgentNotesIOS** opens a vault with search, wikilinks, pins and version history.
- Both need iOS or iPadOS 26.

### Speed

- Search, marks, matching of distant tags, note scanning and large files were measured and made
  faster. The numbers, and the few cases that got slower, are in [docs/specs/perf-hillclimb](docs/specs/perf-hillclimb).

### Security

- Saves, vaults, plugins and agents were reviewed, and the known limits are listed in
  [docs/SECURITY.md](docs/SECURITY.md).
- Accepted dependency advisories, each with its reason, are in
  [docs/security/dependency-advisories.md](docs/security/dependency-advisories.md).
- 164 formal model and trace checks cover saving, closing, reloading, agents and preview updates
  ([inventory](docs/formal/README.md)).
