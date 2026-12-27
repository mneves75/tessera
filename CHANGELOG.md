# Changelog

Notable changes to Tessera and Agents Notes. Versions follow [Semantic Versioning](https://semver.org).

## 1.0.0-beta.1 — 2026-12-27

The first public beta of **Tessera** (a macOS editor compatible with Notepad++ v8.9.9), **Agents
Notes** (Markdown notes for macOS and Linux) and their iPhone and iPad companions, **TesseraIOS** and
**AgentNotesIOS**. It is built on Zed 1.33.0 and Rust 1.100.0.

This entry replaces those of the development builds 1.0.0-beta.7 to 1.0.0-beta.13. Measurements and
design notes keep the numbers of the builds they were made on.

### Tessera

- **Notepad++ compatibility:** 478 of the 480 main-menu commands, and Notepad++'s own formats for
  settings, languages, styles, shortcuts, sessions and user-defined languages.
- **Files:** saves replace a file in one step and never write over a version you have not seen. Code
  pages, encoding detection and mixed line endings are kept byte for byte.
- **Editing and search:** Find, Replace, Find in Files and Projects, Mark and incremental search with
  Boost regular expressions; 81 lexers, brace and tag matching, auto-completion and macros.
- **Panels:** Function List, Document List, Document Map, Folder as Workspace, Project Panels,
  Clipboard History and Character Panel.
- **macOS:** a command-line tool, Quick Look previews, Services, Shortcuts actions and the text tools
  under `Tools › Tessera`. Plugins run in their own sandboxed process.
- **Macros and Run commands** run only while `shortcuts.xml` is signed. If Tessera cannot sign the
  file, saving and **Validate shortcuts.xml** say why.
- **AI is off until you ask:** `pi` starts on the first request, and Codex and Gemini agents run in a
  sandbox over a copy of your files.

### Agents Notes

- A vault of Markdown files with search, wikilinks, tasks, version history and an undoable Trash.
- Live preview with tables, callouts and math, and export to HTML, PDF and PNG. HTML exports load
  nothing from the network.
- Import from Apple Notes and HTML. Notes that appear to hold a secret are kept from agents.
- Sandboxed agents read a copy of the vault and propose changes you apply or undo.

### iPhone and iPad

- **TesseraIOS** edits text files in place, with Boost find and replace and a document inspector.
- **AgentNotesIOS** opens a vault with search, wikilinks, pins and version history.
- Both need iOS or iPadOS 26.

### Speed

- Search, marks, tag matching, note scanning and large files were measured and made faster. The
  numbers and their limits are in [docs/specs/perf-hillclimb](docs/specs/perf-hillclimb).

### Security

- Saves, vaults, plugins and agents were reviewed, and the known limits are listed in
  [docs/SECURITY.md](docs/SECURITY.md).
- Accepted dependency advisories, each with its reason, are in
  [docs/security/dependency-advisories.md](docs/security/dependency-advisories.md).
- 164 formal model checks cover saving, closing, reloading, agents and sync
  ([inventory](docs/formal/README.md)).
