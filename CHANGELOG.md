# Changelog

Notable changes to Tessera. Versions follow [Semantic Versioning](https://semver.org); while the
version is below 1.0, a minor release may change behavior. Milestones are those of
[docs/spec/15-roadmap.md](docs/spec/15-roadmap.md).

## 0.4.0 — unreleased

The first command wave (C1 of the full-coverage plan): 198 of Notepad++'s 480 menu commands are
performed, up from 46; 74 run a Zed action whose behavior matches and 124 are Tessera code that
follows Notepad++'s source line by line. The rest stay visible and disabled, each assigned to its
milestone in [docs/specs/command-wave/map.md](docs/specs/command-wave/map.md) and counted in
[docs/spec/command-coverage.md](docs/spec/command-coverage.md).

### Added

- Edit: line operations (duplicate, split, join, move, remove duplicates, remove empty lines),
  every line sort (lexicographic with and without case, as integers, as decimals with a comma or
  a dot, by length, reverse, random, in locale order), a column selection sorting by its columns, with Notepad++'s "Sorting Error" when a
  decimal key cannot be read, Increase and Decrease Line Indent, Blank Operations, every case
  conversion including Proper, Sentence and ranDOm case, Redact Selection, Insert Date Time (short and long),
  copying the file's path, name or folder, Multi-select All and Next, Paste HTML/RTF content.
- Search: Select and Find Next/Previous and the bookmark line commands (cut, copy, paste,
  remove and invert bookmarked lines).
- File: Open in Default Viewer, Reload from Disk, Save a Copy As, Move to Trash.
- View: full screen, Show Space and Tab, tab to start or end, Unfold Level 1–8.
- Window: Sort By, all ten orders. ?: the web links open their pages when you choose them.

### Changed

- Confine Zed's raw file mutations to Tessera state and system temporary files. Give each pending
  load and Save As its own lifetime, block owner saves during loads, and recognize deleted Unicode
  and parent-folder aliases. Cancelled saves release claims even after their bytes landed.
- Two documents may be saved under new names at the same time; the "Another document is still
  being saved under a new name" refusal is gone.
- Whitespace is hidden until View › Show Symbol › Show Space and Tab, as Notepad++ starts.
- Commands with several selections take them in the order they were made, as Scintilla does,
  and keep the main one.
- A text command leaves the selections where Notepad++ leaves them: a whole-document sort or
  Remove Duplicate Lines puts the caret at the start, Redact Selection before the mask, and Remove
  Consecutive Duplicate Lines, EOL to Space and Trim Both and EOL to Space keep the caret or what
  is left of the selection.
- A window always holds a document, as in Notepad++ (VIEW-CLOSE-1): closing its last document
  opens a new untitled one, and its only tab, when clean and untitled, does not close. Zed's
  welcome page no longer appears, not even for a moment at launch or in a new window.

### Fixed

- A save held while its document was saved under a new name, or while another window converted
  a twin of the file, could land in the other document's encoding; a Save As that never wrote
  (cancelled, or into a folder Zed could not open) could block every later Save As onto that
  file. Each save now carries its own document's text and format from the moment it starts
  ([ADR 0018](docs/adr/0018-vendored-project-save-identity.md)).
- Zed could overwrite, move, copy over or delete an open document's file outside its save
  (creating a file with content, writing settings, renaming, trashing a folder). Those calls now
  write through the save door or are refused while the file is open. A file a Save As just
  wrote, or one being opened, counts as open; files compare by identity, so a hard link or
  another case of a deleted file's name is the same file. Tessera never unpacks archives.

### Not yet

- Selections an indent makes overlap are merged (Zed cannot hold overlapping selections, which
  Scintilla keeps apart); typing through an input method loses the order selections were made.
- Window › Sort By Content Length counts characters with line breaks as one byte until M1 lands.
- Sort Lines In Locale Order compares with macOS's localized compare, not Windows' sort keys; the
  two can disagree on some symbols and ties.
- Split Lines wraps at the width Zed lays the text out in, counting one column a character; it
  does not break where Notepad++'s lexer styles change, so code can split elsewhere.

## 0.3.0 — 2026-11-16

Tessera is now a Rust app on Zed's editor and workspace crates (v1.28.1), with AI requests through
pi ([ADR 0011](docs/adr/0011-rust-on-zed.md), [ADR 0012](docs/adr/0012-pi-over-rpc.md),
[ADR 0013](docs/adr/0013-search-engine.md)). This is milestone M0 of the re-based
[roadmap](docs/spec/15-roadmap.md). The Swift build (0.2.x) moved to `archive/swift/`, where it
still builds and tests.

### Added

- Zed's editor: tabs, split panes, multi-cursor editing, undo, find and replace in the document,
  go to line, syntax colours for Zed's built-in languages.
- Notepad++'s full main menu, generated from `Notepad_plus.rc` (13 menus, 480 commands). The
  commands Tessera performs are enabled; the rest are shown disabled and counted in
  [command-coverage.md](docs/spec/command-coverage.md).
- *Plugins > AI > Ask pi…*: an instruction plus the selection (or the whole document) goes to pi,
  the answer streams in, and *Replace Selection* applies it as one undoable edit. pi runs with its
  tools, MCP, skills, prompt templates and context files off (its extensions stay loaded, since a
  model provider can come from one), and starts only on the first request. pi runs with your login
  shell's `PATH`, so a pi and Node installed through nvm, mise or asdf are found when Tessera is
  opened from Finder.
- Line ending, encoding, language and cursor position in the status bar.

### Changed

- Saving goes through the `safe_save` crate, the Rust port of 0.2.x's save writer: a private
  staging folder and an atomic swap, never a write in place, bound to the file that was opened.
  A save writes the document as it is: no trailing whitespace trimmed, no final newline added.
- Files opened from Finder when Tessera is not running open as tabs of its first window.
- A folder's own `.zed/settings.json` is held back (Zed's worktree trust, nothing trusted), so
  it cannot turn language servers or whitespace rewriting back on.
- Quit and window close ask about every unsaved document, including Quit from the Dock and
  AppleScript `quit`. Save All saves every document it can and names each one it could not;
  Save in the quit question names a file it could not save, and stops there, as Notepad++'s
  close-all does. A save refused by a folder that takes no temporary file names the document.
- Nothing reaches the network unless you ask pi: telemetry, updates, language servers, Prettier,
  Zed's git integration and edit predictions are off. Zed still reads an enclosing git
  repository locally ([ADR 0011](docs/adr/0011-rust-on-zed.md)).
- Closing the last window quits, as Notepad++ does.
- Zed's state stays in Tessera's folder, its logs included: an installed Zed's settings, keymap,
  database and `~/Library/Logs/Zed` are never read or written. The logs need Tessera's one patch to
  Zed, a vendored `paths` crate listed in the
  [portability ledger](docs/spec/portability-ledger.csv).

### Not yet (owned by later milestones)

- CR-only and mixed line endings, NUL-bearing text and Notepad++'s code pages (M1). An EOL or
  encoding conversion saves the file at once, as Zed's selector does; Notepad++ marks it unsaved.
- Untitled documents are named "untitled", not "new 1" (M1).
- A file replaced on disk while it has unsaved edits cannot be overwritten from Zed's
  "changed on disk" prompt: the save is refused because the file is no longer the one that was
  opened, and the edits stay in the buffer for *Save As* or *Discard Edits*. Notepad++'s
  external-change prompts are M2's.
- *Save As* over an existing file is bound when Zed writes it, not when the save panel approved
  it: a file put in its place in between is overwritten. Closing that needs a Zed patch (M2).
- *Move to Other View* and *Clone to Other View* use Zed's panes: they always go right, and
  moving a pane's only tab does nothing. Notepad++'s main and sub view are M2's.
- The question at quit lists a file opened on its own as "untitled" (Zed names a document by
  its path inside a folder). Tessera's own quit question, with Notepad++'s wording, is M2's.
- Zed can lose an edit typed while it reloads a file that changed on disk: the reload replaces
  the typed text and marks the tab saved. Closing it needs a Zed patch; it is M2's first item.
- pi runs in your home folder, and the pi agent may index it and start its own MCP servers
  from its configuration; Tessera sends it only the request's text with tools off (ADR 0012).
  Running pi in a private folder is M9's (AI agent mode).
- Settings › Preferences… is labelled "Settings…" (M7's preferences window).
- Zed's macOS key bindings, not Notepad++'s (M5). Sessions, search syntax, styles, macros,
  plugins and preferences follow the roadmap.

## 0.2.2 — 2026-11-13

### Fixed

- A question raised while an error alert was open, such as *Keep this file in editor?* after the
  file disappeared, was shown on top of that alert. Dismissing the alert destroyed the question
  without an answer, and the workspace then refused New, Close, Save and Quit until Force Quit, which
  lost the kept text. Questions and the Open and Save panels are now sheets on the workspace
  window, and each waits until no other sheet is open there.
- *Keep this file in editor?* closes the file only when **No** is clicked. Ended any other way, it
  keeps the file.
- New, from the File menu or the tab bar, no longer stacks an "Another question is still open"
  alert over an open question. It is refused silently, as Close is.

These rules are in VIEW-EXT-1 ([docs/spec/03-editing.md](docs/spec/03-editing.md)).

## 0.2.1 — 2026-11-12

### Security

- A file that disappeared while open (renamed away by someone else) and is kept and saved comes back
  owner-only: the owner's bits of its last mode, the folder's group, no ACL. Before, it came back
  with the mode and group remembered from loading, which lost an ACL entry denying another user
  (G1) and undid a `chmod` narrowing made after loading (G2). Both were Medium findings of the 0.2.0
  security gate. Hardening K9: [ticket](archive/swift/docs/specs/hardening/k9-recreate-owner-only.md).
- A save puts the replaced file's ACL on the new bytes before writing them, not after. On a volume
  set to ignore ownership, macOS still enforces ACLs; before, a user denied by the file's ACL could
  read the bytes while they were staged. This narrows N4; on such volumes the ACL may still not be
  a reliable control (see VIEW-EXT-1 "Limits"). Hardening K10:
  [ticket](archive/swift/docs/specs/hardening/k10-acl-before-bytes.md).

## 0.2.0 — 2026-11-12

Verified (round 5 and its A4 live part) and released under the security gate's WAIVED verdict;
see the verification record.

Window chrome redesign, colours for every language Notepad++ knows (M4a), and the fixes of the
2026-11-10 audit. Verification record:
[docs/verification/2026-11-11-ui-m4a-fixes.md](archive/swift/docs/verification/2026-11-11-ui-m4a-fixes.md).

### Added

- Syntax colours for every built-in Notepad++ language, in the light and the dark appearance,
  from Notepad++'s own `langs.model.xml`, `stylers.model.xml` and `DarkModeDefault.xml`, through
  Notepad++'s own lexer setup ([ADR 0009](docs/adr/0009-languages-and-styles-extract.md)). A
  file's language comes from its extension, its exact name or its first line.
- Tab bar: a "+" button and a double-click on the empty bar create a document in that view; the
  active tab scrolls into view; an insertion line shows where a dragged tab will land; unsaved
  documents show a dot and read-only ones a lock.
- Status bar: the language, and menus on the end-of-line format and the encoding that run the
  same conversions as the menu bar.
- Shortcuts: Save All ⌥⌘S, Reload from Disk ⌘R, Close All ⇧⌘W.
- The split between the two views can be dragged.
- The window shows the document's proxy icon, and its close button shows unsaved changes.
- `tools/check-launch-window.sh` checks that a launch shows one window; offscreen snapshot tests
  render the window to PNG in both appearances.

### Changed

- The window title is the document's name; the app name and the asterisk are gone.
- One View menu instead of two with the same title.
- A new document, and a file with no line break, use LF, this system's line ending.
- The line-number margin is as wide as its numbers need.
- The Save panel and the Save As offer are sheets on the window.
- A narrow window drops status bar fields instead of clipping them; the window is at least
  400 points wide. In the narrowest window the end of line shows as `CR LF`, `LF` or `CR` and the
  caret as `line : column`, so a 9-digit line and column still fit; VoiceOver reads the full
  labels.
- Dragged tabs travel as their own pasteboard type, so the tab drop targets never take a text
  drag meant for the editor.

### Fixed

- The app could start with no window when macOS did not activate it, for example when launched
  in the background or with the screen locked.
- Saving an untitled document under a name with a known extension now colours it at once.
- A document command could read another document's state after its own document was released.
- After a launch with files, the window title showed "new 1" until the first tab switch.

### Security (hardening pass after the first security gate)

- Save writes only to the file that was opened: the same folder, name and file as when it was
  read. If the path now leads elsewhere (a link swapped in, a replacement, a hard-link alias, a
  swapped parent folder), nothing is written and the external-change question is asked.
- The save writer works through folder descriptors. It stages the bytes in a private folder,
  swaps the file in atomically, checks what it swapped out, and undoes the swap on a mismatch. It
  never deletes an entry it did not create; anything it had to set aside is named in the error.
  Save As and Save a Copy As check their destination the same way.
- On volumes without the atomic swap (FAT, ExFAT) or that ignore ownership, a checked rename is
  used. That leaves a short window, recorded in VIEW-EXT-1.
- "Create it?" for a missing file never empties a file that appeared while it was asked.
- Staged bytes carry no access-control entries inherited from the folder. When a file's group
  cannot be kept, it is saved readable by its owner only.
- A build signed with `TESSERA_SIGN_IDENTITY` gets the hardened runtime and a secure timestamp
  ([ADR 0010](docs/adr/0010-sandbox-and-hardened-runtime.md): not sandboxed).
- `tools/fuzz.sh` fuzzes the file loader and every lexer under AddressSanitizer and
  UndefinedBehaviorSanitizer. `tools/check-advisories.sh` queries OSV for the vendored
  components.

### Session code (in the tree, not connected to the app yet)

- `session.xml` stores a file's language as Notepad++ does, as the Language menu's text
  (`Python`, `Shell`, `None (Normal Text)`); a value Tessera does not know is kept on rewrite.
- `session.xml` stores the user's read-only choice, not the file's permissions.
- A failed snapshot payload write is reported instead of being ignored.
- A snapshot payload is synced to disk before it replaces the previous one.

### Not in this release

- Session recovery is not connected to the app yet: the session code (M2b) is in the tree,
  checkpointed and not accepted. Search (M3) has not started.
- Markdown is a user-defined language in Notepad++; `.md` files are plain text until
  user-defined languages arrive (M4).

## 0.1.0 — 2026-11-10

M0 to M2a: Notepad++'s Scintilla, Lexilla and Boost.Regex search built by SwiftPM; open, edit
and save with Notepad++'s encoding detection, 46 code pages and EOL handling; tabs, two views,
clone and move, external-change detection, and the close and quit prompts.
