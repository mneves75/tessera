# Changelog

Notable changes to Tessera. Versions follow [Semantic Versioning](https://semver.org); while the
version is below 1.0, a minor release may change behavior. Milestones are those of
[docs/spec/15-roadmap.md](docs/spec/15-roadmap.md).

## 0.7.0 — 2026-11-30

Agents Notes, a second app in the workspace, and ACP agents in both apps
(`docs/specs/agentnotes/plan.md`, [ADR 0022](docs/adr/0022-acp-agents.md)). Tessera's editing,
search and formats do not change.

- **Agents Notes** (`crates/agentnotes`, macOS and Linux): a Markdown notes app on Tessera's
  engine with MiaoYan's library, editor and preview. Its interface is in pt-BR.
  - A vault is a folder of Markdown files. The library lists, searches, pins, renames and trashes
    notes, with undo. Notes save a second after the last keystroke, through `safe_save`, and each
    save keeps a version. A note changed on disk while edited keeps both versions.
  - The preview renders math (vendored MathJax 4.1.3 in a QuickJS sandbox), alerts, footnotes,
    wikilinks and task lists. Notes export to HTML (no network), PDF and PNG, and present as
    slides with a presenter view.
  - Tessera's Document Map, outline, clipboard history, text tools and Boost find come through the
    new `tessera_features` crate.
  - Apple Notes import on macOS writes Markdown with an idempotent map, skips the account's
    Recently Deleted folder, keeps notes that look like they hold a secret from agents, and
    reports counts, folder names and hashes, never titles or note text.
  - Ajustes, Histórico de versões, the Lixo, `agentnotes://` routes and an `agentnotes` command line.
  - `crates/agentnotes/bundle.sh [--install]` builds `Agents Notes.app`.
- **ACP agents** (`agent_panel`, `run_workspace`, vendored `agent_servers` as patch 11): Claude,
  Codex and Gemini install from the ACP registry on request and run on the user's own login. Claude is
  withheld on macOS until it can sign in outside the Keychain, and pi stays on `pi_rpc` in
  Tessera because it has no permission gate for commands.
  - Every agent runs under `sandbox-exec` (macOS) or `bwrap` (Linux), where a run's snapshot is
    the only user data it can read. The client refuses terminals and file access, the
    environment is an allowlist, every tool call asks, and installs reach only the registry and
    the entry's pinned hosts.
  - In Agents Notes an agent's changes come back as a changeset: links and HTML it added are
    flagged, Aplicar writes them, and Desfazer undoes them. Notes can be kept from agents.
  - Tessera's AI panel offers Codex and Gemini over ACP beside pi, found on `PATH` (no registry
    install there), each reaching only its npm package or its executable. Edits to open documents
    come back as proposals; new files, deletions and edits past the 64 that may wait are named,
    not offered.
- **`safe_save`** has a Linux backend (`openat2`, `RENAME_EXCHANGE`). Every publishing save
  returns `Saved`, whose `unsynced` carries a folder `fsync` error that came after the rename.
- **`notes_core`**: vault scan, index, search, wikilinks, pins, the secret scanner, the vault lock
  and the importer.
- The security model, its proofs and 40 known residuals are in
  [docs/SECURITY.md](docs/SECURITY.md).

Known gaps against the plan's requirements (`docs/specs/agentnotes/plan.md`, R6–R11):

- **R6:** Claude is withheld on macOS in both apps, and Tessera offers no Claude and no registry
  install. pi runs over `pi_rpc`, not ACP (R10 keeps it there until `pi-acp` has a command gate).
- **R9:** the OS sandbox allows running programs and network access whether or not the user
  approved a call; approval binds only the calls the adapter asks about (residuals 1 and 19).
  Agents are withheld by a fixed list, not by each machine's canary results (residual 32).
  If an already-started run replaces a still-excluded note removing its last link to an attachment
  and the user clicks Aplicar, that attachment is unmarked until Desfazer restores the note
  (residual 36).
- **R11:** the import report counts skipped notes by reason without naming them (residual 33),
  and the trash is recognized by its English and Portuguese names only (residual 31).
- Signed-in agent flows and a live Apple Notes import were not run as tests.

## 0.6.0 — 2026-11-29

Speed, a second security audit, and live verification (`docs/specs/release-0.6.0/spec.md`).
Nothing changes how Tessera looks.

- **Security audit run 2** (`docs/specs/audit-0.6.0/`). Every record from the deep source audit
  at 0.5.0 is fixed, each with a failing test first where AGENTS.md allows one:
  - **Search, regex and Run:**
    - Boost's error message is now `thread_local`, and the global find lock is gone.
    - A Highlight Patterns rule that hits Boost's complexity limit turns off for that buffer.
    - XML tag matching is linear.
    - Find in Files keeps only the lines with hits.
    - Run looks up a bare program name on `PATH`, never in the document folder.
    - A `file:` URL typed in Run passes the same check as a document's file link.
  - **Plugins and Lexilla:**
    - LexFortran's continuation scan stops at the document end.
    - The plugin Seatbelt profile names the `/usr` subfolders it needs instead of `/usr` (which
      included `/usr/local`).
    - Import refuses FIFOs and a subfolder swapped for a link.
    - Queued reply bytes are capped at 64 MiB.
    - Host calls yield to the UI every 8 ms.
    - Quit stops every plugin's process group within one shared grace period.
    - Stopping a plugin that is still starting no longer waits for the start.
  - **AI panel, links and previews:**
    - AI proposals show invisible format characters.
    - Agent tools copy only the document they name.
    - Markdown and SVG preview are refused.
    - Finder aliases to launching files are refused.
    - Cmd-hover never stats a path.
    - A remapped key cannot open the active document in its default viewer without the prompt.
  - **Settings, Fs and build:**
    - The tab width is clamped to 1…256 wherever it enters.
    - Modelines and `.editorconfig` cannot change indentation or the final newline.
    - `Fs::load` is bounded and runs off the UI thread.
    - `build.sh` refuses shared or writable build folders and stages bundles in `mktemp` folders.
  - **UI-thread costs:** repaint layers cover the visible rows only, as Scintilla paints them:
    - smart highlighting (at most 400 lines, as in Notepad++);
    - change history;
    - edge marks;
    - link marks.

    Folded text is skipped. Mark runs rejoin by binary search, and Print builds its attributed
    string off the main thread. Path Completion lists folders on a background task, limited to
    4,096 entries and 250 ms.
  - **Text Filters:** a single nonblocking poll loop drives the pipes, with input bounded per
    pass. Leftover jobs are killed until the shell has exited and is alone in its group, and
    stderr past 64 KiB is drained.
- **Performance** (`docs/specs/perf-hillclimb/spec.md`, round 2; measured as instruction counts):
  - Each edit-and-restyle in the middle of a 50 MiB C file costs 0.60 M instructions instead of
    11.17 M (−94.6 %). Lexilla's mirror now uses Scintilla's own gap buffer and line partitions.
  - Word completion costs 271 M instructions per call instead of 2777 M (−90.2 %), with the same
    results.
  - Brace matching no longer moves the gap on every keystroke.
- **Perf harness:** a typing and scrolling lag probe behind the `perf-probe` feature, which
  release builds never include (`init.sh` checks this). The bench reports instruction counts and
  interleaves binaries for A/B runs.
- **Live feature sweep:** `tools/sweep/` drives every one of Notepad++'s 480 menu commands
  through the real macOS menu bar, plus close, encoding and exit round trips.
- **macOS Classic theme:** the Liquid Glass fork rechecked all 52 system colors against Apple's
  HIG. The theme ships outside this repository.
- **Formal models and property tests:**
  - `./init.sh --formal` model-checks eight explicit state machines in `docs/formal/` with
    everystate 0.4.1, which is installed once into `.scratch/tools` and then runs offline. The
    machines are:
    - safe save;
    - reload;
    - the snapshot payload;
    - app position;
    - the pi panel;
    - plugin sessions;
    - plugin groups;
    - Text Filters.

    The findings are in `docs/formal/FINDINGS-save.md` and `FINDINGS-rpc.md`.
  - Property tests (proptest) extend 21 fixed bugs to their whole input space in `npp_core`,
    `npp_regex`, `tessera_cli`, `safe_save` and `pi_rpc`.
  - `docs/formal/bug-ledger.csv` (`tools/bug_ledger.py`) lists every fix commit with the test
    that guards it.
  - `docs/formal/check.sh` runs everystate only when the binary's sha256 matches the published
    0.4.1 macOS build, checked before it first runs. A binary that merely reports version 0.4.1 is
    refused, and so is npm's `.bin` launcher: `EVERYSTATE` must name the native binary, which
    `init.sh` sets.
  - A `plugin_rpc` test checks that a plugin's stderr, a record that is not JSON and a rejected
    shortcut key reach the debug log only as byte counts (`7b91c655`). The bug ledger has no open
    candidate left.
- **Saving:**
  - When a file is replaced on disk during a save and the swap cannot be cleanly undone, the
    message names where the other file is kept and no longer claims the document was not saved
    (finding S4).
  - A save never reports a failure once the new bytes are published, so the old bytes are no
    longer lost when a late `fstat` fails.
  - The folder is fsynced after the rename. This narrows, but does not close, the window in which
    a power cut undoes a save.
  - When a prior backup cannot be put back, the error names where it was kept.
- **Editing:**
  - A key typed just before Zed's file-watcher reload starts is kept, because the reload now runs
    only while the document is still unmodified.
  - A zoomed window keeps its own normal frame for the session, also when it enters full screen
    from zoomed.
  - An `.editorconfig` glob matches by character, not by byte, as EditorConfig's own matcher does.
- **`./init.sh`:**
  - It runs its checks in four parallel lanes. Every check still records one `tests.json` row,
    and Ctrl-C stops every lane and exits 130.
  - It also checks the code page tables and the lexer goldens.
- **Removed** the archived Swift build (`archive/swift/`, 0.2.x), along with `./init.sh --archive`.
  Tag `v0.5.0` keeps both. The code page sources moved to `tools/codepages/`, the lexer-golden
  oracle to `tools/gen_lexer_goldens/oracle/`, and the hardening and UI chrome specs to
  `docs/specs/`.

## 0.5.0 — 2026-11-24

- Added 13 BBEdit-inspired macOS power-editor features under `Tools › Tessera` (plus `Command Palette…` `⌥⌘P` and `Open File by Name…` `⌘⇧O` in the `Tessera` app menu), keeping Notepad++'s generated menu bar (`478/480` commands), shortcut table (`⌘⇧P` stays `IDM_MACRO_PLAYBACKRECORDEDMACRO`), and XML formats untouched (`docs/specs/bbedit-features/spec.md`):
  - **Command Palette (`⌥⌘P`) & Open File by Name (`⌘⇧O`)** (`MAC-NAV-1`): localized searchable command runner with focus-restoring dispatch, and fuzzy file switcher across open/untitled tabs, Project Panels, and Folder as Workspace roots (bounded 2,000-entry scan).
  - **CLI `tessera results`, `tessera find`, and `tessera diff`** (`MAC-CLI-2`): pipe compiler/linter output into the clickable Search Results panel with caller `cwd` and custom Boost regex (`-p`/`--pattern`, `-t`/`--title`), search files locally or in `--gui` with Notepad++ Normal/Extended/Regex + encoding detection, and open files with a unified diff (`tessera.1` updated and lint-clean).
  - **Unix Text Filters** (`MAC-FILTER-1`): `Apply Unix Text Filter…` and `Paste Using Filter…` pipe text through local commands or executable scripts in `<settings>/Text Filters/` (enumerated via the settings door) with login-shell `PATH`, isolated process group, 16 MiB stdout cap, 15 s shared deadline, and buffer-revision guard.
  - **Expanded Shortcuts App Intents** (`MAC-INT-1`): sandboxed extension (`TesseraIntents.appex`) grows from 4 to 8 intents (`Extract Lines Containing`, `Delete Lines Containing`, `Process Duplicate Lines`, `Transform Text` with 19 ops); main-app foreground intents grow to 3 (`Get Front Document Text` with source enum, `Set Front Document Text` with target enum, `Set Front Document Selection Range`).
  - **Search Extract, Process Lines Containing & Find & Select All** (`MAC-SRCH-1`): extract matches (honoring In Selection and mode replacements) to a new tab, extract/delete matching or non-matching lines (Normal/Extended/Regex), and multi-select every match on CRLF/CR/LF views.
  - **Pattern Playground** (`MAC-REGEX-1`): live Boost.Regex tester showing `$0` and `$1..$9` captures, live replacement preview (including deletions), and syntax cheat sheet.
  - **Zap Gremlins & Unicode / Quote Hygiene** (`MAC-TEXT-1`): delete, replace with `•`, or escape control/NUL/zero-width/non-ASCII characters; NFC/NFD, strip diacriticals, convert to ASCII, normalize spaces, educate/straighten quotes—all EOL-preserving.
  - **Built-in Diff / Compare** (`MAC-DIFF-1`): Compare Active Views (Main vs Sub View or MRU tabs) and Compare Against Disk File (bounded off-thread Histogram diff in a clean read-only `Diff` tab).
  - **Highlight Patterns & Native macOS Spell Checking** (`MAC-HL-1`, `MAC-SPELL-1`): persistent live Boost regex/literal highlight rules stored via the `0600` settings door (`tessera-highlight-patterns.json`), and offline `NSSpellChecker` highlighting + Find Next Misspelled Word (1 MiB cap, skipped in large-file mode).
  - **Power Text Transforms & Clipboard/Export** (`MAC-TEXT-2`): regex-keyed Sort (total numeric/lexical order) and Deduplicate, RFC 4180 multiline CSV/TSV Columns (Extract/Rearrange/Delete), Canonize batch lookup replace, Prefix/Suffix Lines, Hard Wrap, Copy/Cut & Append, Paste & Match Indentation (caret-inserting), and Copy as Styled HTML/RTF.
  - **Hex Dump, Transparent `.gz`/`.bz2` & Ergonomics** (`MAC-INSPECT-1`, `MAC-ERG-1`): canonical Hex Dump (4 MiB output cap), bounded read-only multi-member `.gz`/`.bz2` decompression (64 MiB cap), Open Counterpart (`.h`/`.cpp`, `.ts`/`.test.ts`, etc.), auto-soft-wrap for lines > 8,192 bytes, and opt-in indent-only `.editorconfig` support (four new toggles in Preferences › Tessera).
- Closed the security audit (`docs/specs/audit-0.5.1/`):
  - **Run and links:** `Launch::Url` is kept separate from document-folder paths. File links are re-checked after the prompt and need effective execute access.
  - **Plugins:** `openFile` prompts before the path lookup and defaults to Deny. The Seatbelt profile denies `sysctl-read` for `KERN_PROC_ALL`, and the private plugin store drops inherited ACLs (ADR 0020).
  - **AI proposals:** hidden and bidi characters are shown, and proposals are addressed by stable id.
  - **Bounds:** Highlight Patterns share one match and time budget with UTF-8 bounds per repaint. Find in Files skips folders it has already visited and caps file reads. XML readers share attribute and namespace bounds. `LexAccessor::operator[]` is clamped to the document, the NSIS lexer stops copying at the document end, and `npp_regex` treats Unicode noncharacters as whole characters.
  - **Hardening:** CLI control characters are escaped, the HMAC compare runs in constant time, and Quick Look decodes XML in one pass. Closing a tab with No retires its snapshot payload.
  - **Fuzzing:** libFuzzer harnesses for Lexilla, `npp_regex` and uchardet run under ASan+UBSan, and `init.sh` runs the vendored C/C++ under the sanitizers.
- **Window persistence:** `AppPosition` is flushed 500 ms after a move or resize ends. The display UUID is kept in `UserDefaults`, so `config.xml` stays Notepad++-compatible, and ties go to the primary monitor.
- **Vendored Zed v1.28.1 patches:** fixed the reload-task leak on error paths, the +28 px growth on later windows, tab hover refresh, and allocation on `LineLayoutCache` hits.
- **Performance** (`docs/specs/perf-hillclimb/spec.md`, interleaved medians):
  - **Launch:** an empty launch reaches its first window in 643 ms instead of 1720 ms. The theme font resolves through CoreText's family list, and the face catalog is built only when no family matches.
  - **Large files:** a 50 MiB C file needs 835 ms of CPU to idle instead of 8759 ms, and peaks at 576 MB instead of 2443 MB. Zed's tree-sitter grammars are gone, and Notepad++'s advanced auto-indent (`MaintainIndent="2"`) is ported natively (`npp_core::indent`, EDIT-INDENT-1).
  - **Smart highlighting** no longer builds a search engine when nothing is selected.
  - **Binary size:** the release binary ships stripped, at 117 MiB instead of 167 MiB, with its symbols kept in a packed dSYM.

## 0.4.2 — 2026-11-24

- `View › View Current File in › IE` (`IDM_VIEW_IN_IE`) is adapted on macOS as **Browser** and
  opens the saved file in the user's default web browser (Launch Services' `https:` handler via
  `open -a <browser> <file>`). Tessera now performs 478 of Notepad++'s 480 main-menu commands.
- `safe_save` preserves and restores the prior backup on document-swap failure even on filesystems
  without `RENAME_SWAP` support (`SEC-11`).
- Quick Look (`SessionPreview.swift`) streams `.session` files directly from disk via `InputStream`
  and aborts XML parsing once the `10,000`-entry cap is reached, keeping peak memory and latency
  far below macOS extension limits even at `64 MiB`.
- Native macOS 26/27 Liquid Glass app icon (`apple/AppIcon.icon`, compiled via `actool` into
  `Assets.car` with Light/Dark/Tinted appearances and `AppIcon.icns` fallback for macOS 12–15).
- Completed line-by-line `gate:audit` over the remaining first-party delta (`3f813c01..224f796f`)
  and resolved all 11 findings: `ReloadByteLoader` binds reloads to buffer `EntityId` so twin tabs
  never cross authorizations out of order; deleted-file No closes synchronously via
  `Pane::remove_item` after rechecking both version and path; `QuitGuard` is constructed
  synchronously in `quit_then`; Find in Files keeps Scintilla's open-buffer engine for Regex mode;
  Replace in Files rolls back single-transaction buffer edits on refused saves; Cloud & Link `URL`
  preferences support all five modes (`0`–`4`) with independent checkboxes; lexer highlights
  preserve named italic default faces; fallback font suffix parsing preserves trailing slant after
  weights; and `verify_lifecycle_model.py` enforces exhaustive BFS completion and strict Z3 `sat`
  checks on negative controls.

## 0.4.1 — 2026-11-24

- Every toolbar button uses an icon. Command names appear in tooltips and accessibility labels.
- Narrow windows offer the remaining toolbar commands under a chevron.
- Preferences can switch between Light mode, Dark mode, and Follow macOS.
- Style Configurator and Preferences fit smaller windows in Light and Dark Mode. Their content
  scrolls while the actions stay visible. Both keyword boxes keep their multiline height in a
  compact Style Configurator.
- Style Configurator opens the macOS Fonts and Colors panels. Font and color changes preview
  immediately. Save & Close writes the changes to the selected XML theme, and Cancel restores
  the saved styles.
- Choose a theme from Style Configurator, with a save or discard choice for pending edits.
  Default extensions and keywords are visible alongside user extensions and keywords.
- Style Configurator links to the matching Preferences page and keeps pending style edits on
  return. Its Transparency control adjusts the popup independently of the editor.
- The default palette follows macOS with Zed's One Light and One Dark. Imported Notepad++ theme
  colors and explicit appearance choices still apply.
- Lexer styles show their own font sizes on a shared baseline. Caret placement and wrapping
  account for the styled advances. Mixed-size lines place tabs on the default font's pixel grid.
- The BASIC, Caml and Hollywood lexers check character bounds before using their ASCII lookup tables.
- The Erlang lexer reads long radix prefixes without signed overflow and keeps their previous styles.
- Charset detection stores its intermediate state-machine states in a type that can hold them.
- Normal and Extended Find in Files and Find in Projects search matching open buffers in the
  background, using the unsaved text from when Find All started.
- Open File in Tessera appears in macOS Services for selected files and opens them through
  Tessera's normal Finder route.
- Peek on document map previews an inactive tab's live document in the visible map.
- Preferences searches localized page and control labels. Use Selection for Find sets the
  search from the editor, and Find shares its query with the macOS Find pasteboard.
- Save and Save All warn before losing characters in legacy encodings. The warning applies
  to the document and revision it describes, and defaults to Cancel.
- File › Rescued Documents opens discarded untitled text from Tessera's private recovery
  folder. Recovery retention defaults to seven days and is configurable in Preferences.
- Shortcuts can sort lines or replace text through the editor's Rust operations. The
  foreground document's text is available to explicit, locally authenticated Shortcuts actions.
- The native Open panel chooses a character set. Save As chooses encoding and line endings.
  The confirmations for lossy writes also cover Save As, Save a Copy As and macro saves.
- Saving an open file checks for in-place changes made by another app. Overwrite approval
  applies to the revision shown in the warning.
- Text Direction RTL and LTR use Core Text geometry and apply to both views of a cloned tab.
  The app now performs 477 of the 480 Notepad++ menu commands.
- Font loading strips stray quotes from `stylers.xml` font names (such as `"'Geist Mono Semibold'"`)
  and resolves Core Text face names, PostScript names and weights without falling back to Menlo or
  Helvetica; syntax highlights preserve the configured base font weight, printing uses the resolved
  Core Text weight, and UDL Styler exposes font family and size controls.
- Preferences exposes over 45 additional `config.xml` controls across 13 pages, Windows dialog adds
  Shift-click range selection, ⌘A, ⌘C and Copy Name(s)/Path(s), and multi-display restoration picks
  the display with the largest overlap.
- Save, backup and close/quit hardening: backups stage the document first and refuse symlinks via
  `O_NOFOLLOW`/`O_NOFOLLOW_ANY` with rollback on swap failure; Close All and Quit atomically recheck
  post-prompt edits, format changes and new windows, use ref-counted deferred `ClosingOnQuit`, and
  guard against re-entrant quits (formally checked with Z3 + explicit-state BFS); twin-window
  reloads bind authorization to each request before blocking I/O; Save As defers live format/undo
  mutations until write landing and checks format epochs; Save All and dirty indicators consistently
  use `has_unsaved_edits()`.
- Core editing, search and security fixes: fixed `block_comment` UTF-8 boundary panic, RTL
  Backspace, off-UI-thread Find/Replace in Files open-buffer planning with Save As rebind scope
  revalidation, macro pending-input flush and re-entrancy locking, Boost regex backward match
  preservation, O(N²) search/mark/macro loops, `tessera-cli` symlink spawn loop and read deadline,
  Quick Look `.session` byte/entry limits, plugin prompt sanitization, scrollable full-diff
  inspection before applying truncated AI proposals, and `0600` private writes for `config.xml` and
  `shortcuts.xml`.

## 0.4.0 — 2026-11-21

Milestones M1 to M9 of the [roadmap](docs/spec/15-roadmap.md) on top of 0.3.0's walking skeleton,
merged on `feat/integration` with review rounds against Codex. Counts, from the generated docs:

- Commands: 475 of Notepad++ v8.9.9's 480 main-menu commands are performed, 58 by a Zed action
  and 417 by Tessera code that follows Notepad++'s source. 0.3.0 performed 46. The other 5 stay
  visible and disabled, each with its reason
  ([command-coverage.md](docs/spec/command-coverage.md); see Known gaps).
- `config.xml`: Tessera reads and writes all 309 fields at v8.9.9's layout. 254 are applied,
  44 are kept with no effect on macOS, 1 is kept with no effect yet, and 10 are kept for other
  reasons: the updater's 4 rows, `HighLightNonHtmlZone`, `lightTabUseTheme`, `ToolBar`'s icon
  set (Notepad++ draws `DarkMode`'s), `shortcutsXmlHMAC` and the 2 search-engine rows
  ([02-formats/config.md](docs/spec/02-formats/config.md), CFG-FIELD-1).

### Added

**Files and sessions**
- `session.xml` is restored at launch when `rememberLastSession` is on. File > Load Session and
  Save Session. Session files carry each document's first visible line, bookmarks, folds, sub
  view, user language and Folder as Workspace roots. `KeepSessionAbsentFileEntries` keeps a
  missing file as a placeholder tab.
- Session snapshots and periodic backup (VIEW-SNAP-1), off by default (CFG-DEV-6). With them on,
  quit asks nothing and the next launch restores the unsaved text.
- Backup on save: the Simple and Verbose backups of Preferences > Backup, in the folder it names
  (FILE-BACKUP-1).
- Notepad++'s external-change rules (VIEW-EXT-1): Tessera checks each open file when the window
  or tab becomes active and asks Notepad++'s questions about a file changed or deleted on disk.
  Silent update and "update all" follow `Auto-detection`. View > Monitoring follows a file as
  `tail -f` does.
- Large-file mode (VIEW-LARGE-1): a file over `largeFileRestriction`'s size opens without word
  wrap, styling, language detection, snapshots or backup. Its four gates switch off brace
  matching, smart highlighting, clickable links and auto-completion. A file over 2 GB gets
  Notepad++'s question first.
- File > Rename, Save a Copy As, Move to Recycle Bin (the macOS Trash), Reload from Disk, Open in
  Default Viewer, Recent Files with its three commands, Move to and Open in New Instance.
- `multiInst`: under "Always in multi-instance mode" a Finder or command-line open makes a new
  window, and under "Open session in a new instance" a session loads in a new window when the
  front one is not empty; each window stands for an instance (VIEW-INST-2).
- A file whose extension is `sessionExt` opens as a session, and one with `workspaceExt` opens in
  Project Panel 1 (FILE-OPEN-EXT-1).
- `addNewDocumentOnStartup`, `useContentAsTabName`, and the new document's `lang`, `udl` and
  `codepage` from Preferences > New Document.
- Every Open and Save panel starts in the folder `openSaveDir` names (FILE-DIR-1).

**Encodings**
- Notepad++'s 46 code pages from its pinned tables, its uchardet detection and its load order
  (ENC-LOAD-1, ENC-CP-1). `DetectEncoding` is honored, in documents and in Find in Files.
- CR-only and mixed line endings are kept byte for byte; an unedited line saves as it was read
  (ENC-EOL-1). Edit > EOL Conversion to Windows, Unix and Macintosh (CR).
- The Encoding menu (ENC-MENU-1), including Encode in ANSI and Convert to ANSI, where ANSI is this
  Mac's Windows code page for its language (CFG-DEV-7). A save that would lose characters is
  asked about first (MAC-SAVE-1).
- A file Tessera cannot write back as it read it opens read-only (ENC-EX-7).
- Untitled documents are named "new 1", "new 2", as in Notepad++.

**Editing**
- Edit menu: line operations, every line sort (including a column selection keyed on its
  columns), Blank Operations, every case conversion, Redact Selection, Insert Date Time (short,
  long and customized, with `reverseDefaultOrder`), clipboard paths, Comment and Uncomment with
  the document language's symbols, Copy, Cut and Paste Binary Content, Paste HTML and RTF
  content, Read-Only Attribute in Windows (the owner write bit), Split Lines (at the edge column
  when one is set, and where the lexer's style changes, EDIT-SPLIT-1), Multi-select All
  and Next, Begin/End Select, the Column Editor (its fields kept in `config.xml`).
- Auto-completion from Notepad++'s `autoCompletion/` files: words, keywords, Function Completion
  and call tips, with `autoCAction`, `triggerFromNbChar`, `autoCIgnoreNumbers` and how Enter and
  Tab accept. Path Completion matches the typed prefix, and `~/` names the home folder.
- Auto-insert closes the pairs Preferences > Auto-Completion turns on (EDIT-PAIR-1).
- Brace matching (EDIT-BRACE-1), XML and HTML tag matching (EDIT-TAG-1) and smart highlighting
  (EDIT-SMART-1) paint as Notepad++ does, in its style colours, in place of Zed's.
- Notepad++'s link detection (EDIT-URL-1), checked against its own UrlDetection cases. A double
  click opens a link; one that could start a program asks first (CFG-DEV-8).
- Word characters and delimiter selection from `config.xml` (EDIT-WORD-1); `backspaceUnindent`;
  Cut and Copy with no selection take the line (`lineCopyCutWithoutSelection`), and grey out
  when Preferences says so; `multiSelection` off adds no selection from any command;
  `columnSel2MultiEdit` off leaves a column selection as one caret; drag and drop and
  `rightClickKeepsSelection`.
- Search > Change History and its margin; Clear empties undo.

**Search**
- The Find window, with its Find, Replace and Mark tabs, its history and its options kept in
  `config.xml` (SRCH-CFG-1, SRCH-HIST-1). Normal, Extended and Regular expression modes, the last
  through Notepad++'s own Boost regex code (ADR 0013).
- Find in Files, Replace in Files and Replace in all open documents. Find in Projects and
  Replace in Projects search the checked Project panels (SRCH-FIP-1).
- The search results panel with Find All, double-click to open a hit, and Next and Previous
  Search Result; `FinderConfig` is applied.
- Mark All, token styles 1 to 5, Clear all Styles, Jump, Copy Styled and Copy Marked Text,
  bookmarks and the bookmark line commands.
- The incremental search bar (SRCH-INC-1), above or below the document as config.xml says, with
  its three boxes kept. Find Characters in Range. Select and Find Next and Previous, Find
  (Volatile) Next and Previous.

**View and tabs**
- Notepad++'s tab bar settings through the vendored pane (VIEW-TABBAR-1): hide, close buttons,
  double-click to close, `quitOnEmpty`, compact labels, tab colours, the tab menu from
  `tabContextMenu.xml` or Notepad++'s built-in one, greyed and checked per document.
- A hovered tab shows its document (`docPeekOnTab`, VIEW-PEEK-1). The window title follows
  `titleBar short` (VIEW-TITLE-1).
- Show Symbol: space and tab, end of line (a CR LF break draws a CR and an LF label),
  non-printing and control characters, wrap symbol, indent guides, with their `config.xml`
  modes and colours.
- Margins, current line, the edge (line and background mode, EDIT-EDGE-1), scrolling, padding,
  `lineWrapMethod`, zoom kept in `config.xml`.
- The main and sub view as Notepad++'s (VIEW-MOVE-1): Move and Clone to Other View go to the
  other view, never a third pane, and the split sits where `ScintillaViewsSplitter` says. Zoom,
  vertical and horizontal scroll sync.
- Full screen, Post-It, Distraction Free, Always on Top, Hide Lines, Fold and Unfold Level 1–8
  and Current Level (`enableFoldCmdToggable`), Summary, Window > Windows... and Sort By.
- The status bar follows `config.xml`.
- Notepad++'s toolbar along the top of each window, its buttons in its order, greyed and pressed
  as their menu items, with `ToolBar` hide and `DarkMode`'s icon sets (VIEW-TOOLBAR-1); the
  buttons `toolbarButtonsConf.xml` hides stay hidden (CFG-TOOLBAR-1).
- The menu bar greys and checks items by the active document's state, as Notepad++'s
  `checkDocState` does (CMD-STATE-1, CMD-CHECK-1).
- `TabBar multiLine` wraps the tabs into rows, `TabBar vertical` stands them in a column beside
  the document, and `borderWidth` leaves its gap around the editor (VIEW-TABBAR-1).
- Ctrl+Tab and Ctrl+Shift+Tab switch documents, through Notepad++'s switcher when `TaskList` is
  on, in last-use order under `MRU` (VIEW-SWITCH-1).
- `AppPosition` places the first window, maximized or not, and quit writes it back; `-x` and
  `-y` win over it (VIEW-POS-1).

**Styles and languages**
- Every language in Notepad++'s `langs.model.xml` is coloured by Notepad++'s Lexilla 5.5.5
  through a Zed highlight overlay (ADR 0017); Zed's grammars stay for brackets, indentation and
  outline only. A file's language comes from its extension, name or first line.
- `langs.xml`, `stylers.xml` and the themes are read and written; the Style Configurator with
  live preview and its global override's seven checks; light, dark or the system's mode from
  `DarkMode`.
- User-defined languages: read, coloured with LexUser, and edited in Language > Define your
  language (UDL-DLG-1..6). The Language menu follows `langsExcluded` and `langMenuCompact`.
- `backSlashIsEscapeCharacterForSql` reaches the SQL lexer.

**Panels**
- Function List (checked against Notepad++'s 46 FunctionList unit tests), Document List with its
  columns, groups and tab colours, Document Map (Zed's minimap), Folder as Workspace, Project
  Panels 1–3 with Notepad++'s `.workspace` files, Clipboard History and the Character Panel.
- Folder as Workspace moves, copies, renames and creates nothing; folders dropped from Finder
  become roots; `isFawSymlinkAllowed` off lists no symbolic link. Panels reopen at launch as they
  were.
- Document List rows carry their status icon and path tooltip, groups fold, several rows can be
  selected, and the right click shows Notepad++'s menus (DL-ICON-1, DL-MENU-1); Enter, Up and
  Down work as there (DL-KEY-2).
- Folder as Workspace's own entries: Open, Copy File Name, Find in Files..., Reveal in Finder,
  Open in Terminal, the empty area's Add and Remove All (FAW-MENU-2), and Locate Current File
  (FAW-LOCATE-1).
- Project Panels: Move Up and Down, New and Reload Workspace, Save a Copy As, Modify File Path in
  Notepad++'s dialog (PRJ-PATH-1), folds, drag and drop (PRJ-DND-1), missing files shown
  invalid, and the keys Delete, Enter, F2 and ⌘↑/⌘↓ (PRJ-KEY-1). Hiding a panel with unsaved
  edits asks to save it (PRJ-HIDE-1), and so does quit (PRJ-QUIT-1).
- `config.xml`'s `<ProjectPanels>` workspaces load when a panel first shows and are written at
  quit; a workspace opened as a file becomes panel 1's (PRJ-CONFIG-1..3).
- The Function List keeps each document's search text and Sort across switches (FL-PANEL-2).

**Macros and Run**
- Macro recording and playback, Save Current Recorded Macro and Run a Macro Multiple Times;
  `shortcuts.xml` macros and Run commands round-trip.
- Run > Run... with its history (RUN-HIST-1), saved Run commands, and Validate `shortcuts.xml`.
- Settings > Shortcut Mapper, including the running plugins' commands; Notepad++'s key bindings
  and the user's `shortcuts.xml` replace Zed's (CMD-KEY-1).
- Tools: MD5, SHA-1, SHA-256 and SHA-512, from text or files, and into the clipboard.

**Plugins**
- Plugins run out of process over the `tessera-plugin/1` JSON-RPC protocol, under
  `sandbox-exec` (ADR 0020, chapter 10). The Plugins menu, Plugins Admin for installed plugins,
  Import plugin(s), per-path consent for the files a plugin opens, and an allowlist of the
  commands it may run. Sample: `examples/plugins/upper`.

**AI (pi)**
- Opt-in agent mode (MAC-AGENT-1, ADR 0021): pi gets four Tessera tools (list, read, propose an
  edit, literal find) and no built-in tools; each proposal is applied or rejected as one undo
  step.

**Preferences**
- Settings > Preferences... with Notepad++'s 24 pages; each disabled control says why.
- Localization: all 95 of Notepad++'s nativeLang files relabel the menus, Preferences and
  Notepad++'s message boxes, switched at once (L10N-MSG-1).
- The editor's context menu is built from `contextMenu.xml`; Change Search Engine.

**Printing**
- File > Print and Print Now through the macOS print panel, with `config.xml`'s header and
  footer (with their variables), line numbers, form feeds, colours, fonts and margins.

**macOS integration**
- `tessera-cli`, bundled in Tessera.app, takes Notepad++'s command-line flags and talks to the
  running app over a 0600 user socket: open, list, goto, run, text and wait (MAC-CLI-1).
  `-nosession` starts without the session. `tessera -` opens standard input, up to 8 MiB, as an
  unsaved untitled document. Tessera › Install Command Line Tool… links `tessera` where the user
  picks, and the bundle ships the `tessera.1` man page.
- Notepad++'s command-line flags, at launch and through `tessera-cli` (CLI-APP-1, CLI-TOOL-1):
  folder and wildcard arguments (with `-r`), `-ro`, `-fullReadOnly`,
  `-fullReadOnlySavingForbidden`, `-monitoringMode`, `-monitor`, `-openSession`,
  `-openFoldersAsWorkspace`, `-udl=`, `-n`, `-c`, `-l` and `-p` per named file, `-x`, `-y`,
  `-alwaysOnTop`, `-notabbar`, `-titleAdd=`, `-L`, `-noPlugin`, `-pluginMessage=`, `--help`,
  `-loadingTime`, and `-export=functionList` and `-quickPrint`, which run hidden and quit.
  `-systemtray` is read and ignored. An app `tessera-cli` starts gets every flag only a first
  instance reads.
- `-qn=`, `-qt=`, `-qf=` and `-qSpeed` type a quote into a new document, as Notepad++'s ghost
  typing does (CLI-APP-3).
- A Quick Look preview of Notepad++ session files (MAC-QL-1), App Intents "Open in Tessera" and
  "New Tessera document with text" (MAC-INT-2), and the "New Tessera Document with Selection"
  service (MAC-SVC-1).
- `-settingsDir=<path>` makes that folder Notepad++'s settings tree for the run; a path that is
  no folder gets Notepad++'s "Invalid directory" message and the default folder.
- A question before reopening after an interrupted launch (MAC-LAUNCH-1).
- An "Index recent files in Spotlight" preference, off by default (MAC-SPOT-1).
- Dark mode's colour tone and custom colours (`DarkMode colorTone`, `customColor*`) colour the
  tab bar, tabs, status bar, panels, text, borders and hovered and disabled controls.
- Open Containing Folder's cmd and PowerShell items open Terminal; View Current File in
  Firefox, Chrome and Edge.

**Build**
- `init.sh` and `build.sh` compile with the pinned toolchain's own `rustc`, `cargo-clippy` and
  `rustfmt` (`tools/pinned_toolchain.zsh`) and stop with the install command when it is missing,
  under `set -e` too.
- `init.sh --advisories` runs `cargo audit` offline against `.cargo/audit.toml`, whose ignored
  advisories each have a verdict in `docs/security/dependency-advisories.md`.
- `tools/build_apple.sh` builds and signs the Quick Look and App Intents extensions with
  `swiftc`; `build.sh` checks the bundle (`tools/check_bundle.py`) and `init.sh` runs their Swift
  tests (`tools/apple_tests.sh`).
- Notepad++'s own test oracles run as tests: the FunctionList cases, UrlDetection, the
  xmlValidator schemas against the files Tessera writes, and round trips of the shipped model
  files (`TESSERA_NPP_ORACLE`).
- Seven Zed crates are vendored with recorded patches: `editor`, `language`, `paths`, `project`,
  `project_panel`, `ui` and `workspace` (`tools/vendor_zed.py`,
  [portability-ledger.csv](docs/spec/portability-ledger.csv)).

### Changed

- Zed's search bar, key bindings, link finder, bracket highlight and selection highlight are
  replaced by Notepad++'s.
- An EOL or encoding conversion is an unsaved edit, as in Notepad++; 0.3.0 saved it at once.
- Every close asks Notepad++'s questions in its words, through Tessera's own close sequence
  (ADR 0015): File > Close, ⌘W, the tab's close button, middle click, double click and tab menu
  ask `Save file "<path>" ?` with Yes, No and Cancel, and No never reloads (VIEW-CLOSE-1).
  Quit and window close ask `Save file "<path>" ?` about
  each unsaved document, with Yes to all and No to all, before Zed's question, which then asks
  nothing. Yes on a read-only document is refused there too, with no Save As panel. Save All asks first when `SaveAllConfirm` says so.
  A window always holds a document (VIEW-CLOSE-1), and Zed's welcome page never shows.
- Each save carries its own document's text and format from the moment it starts, and two
  documents may be saved under new names at once
  ([ADR 0018](docs/adr/0018-vendored-project-save-identity.md)).
- Zed's raw file writes are confined to Tessera's data folder and the system temp folder; a
  write onto a user file is refused.
- No `git` process starts: Zed's git store tracks no repository (FAW-GIT-1). 0.3.0 still read an
  enclosing repository.
- `quitOnEmpty` closes only the window whose last document closed, and quits from the last
  window (VIEW-QUIT-1).
- In snapshot mode, a quit that cannot trust a snapshot asks Notepad++'s `NoBackupDoSaveFile`
  question in place of Zed's.
- Quit's closes keep off the recent list exactly when `rememberLastSession` is on, as in
  Notepad++, `-nosession` or not (FILE-RECENT-1).
- Folder as Workspace's Reveal in Finder selects a folder in Finder too, in place of Zed's
  Reveal in Finder; Notepad++ opens the folder itself.
- Whitespace is hidden until View > Show Symbol turns it on, as Notepad++ starts.
- Commands with several selections take them in the order they were made, and leave the
  selections where Notepad++ leaves them.

### Fixed

- Tessera raises its open-file limit at startup (MAC-FD-1): opened from Finder it had 256, and
  Find in Files skipped folders past that without a message.
- Find and Replace in Files walk the folder off the UI thread and keep open only the folders
  above the file they are at, so the window no longer freezes during a walk and a large tree is
  searched whole; a folder that cannot be listed is logged.
- A command-line file that does not exist no longer stops the launch: the app and
  `tessera-cli open` and `wait` ask "Create it?" as Notepad++ does (VIEW-OPEN-1.2).
- Zed could lose an edit typed while it reloaded a changed file and mark the tab saved; the
  vendored `language` crate keeps the edit (ADR 0016).
- Save As over an existing file is bound to the file the panel approved, not the one found when
  Zed writes (ADR 0018).
- Close All asks once per document across both views; a Yes on a read-only edit refuses and
  stops Close All instead of closing the tab unsaved. Close All but Pinned closes in both views,
  and a pinned document keeps its pin when moved or cloned.
- A queued reload is decided from its buffer's state in its turn, so an edit made while another
  file reloads is kept.
- Session recovery keeps two drafts of one file apart, restores an untitled clone as one
  document, keeps each draft's encoding and line endings, keeps the draft the corruption backup
  names, and never leaves quit waiting.
- Tag matching folds a long tag name once per search, not at every position, and never ends a
  name inside a multi-byte character.
- Several files from the command line, File > Open or a drop open as tabs in the order given,
  not sorted or in the order they finished loading (VIEW-OPEN-1).
- File > New and Open append tabs to the active view when an earlier tab is active (VIEW-TAB-1).
- Clicking the current row in Document List keeps keyboard navigation in the list (DL-KEY-1).
- Up and Down select rows in Function List. Enter opens a file or toggles its folder in Folder
  as Workspace (FL-PANEL-4, FAW-KEY-1).
- With brace matching off (a large document's gate), no brace scan runs (EDIT-BRACE-1).
- Hovering the tab of a huge one-line document reads only the peek's first 100 characters
  (VIEW-PEEK-1).
- The Function List's language table follows v8.9.9's 97 language types and 25 UDL slots, so
  `escseq` and structured text find their rule files (FL-LOAD-2).
- A new window no longer reopens the panels Zed's saved docks held; `DockingManager` alone
  reopens them (PANEL-KEEP-1).
- `-n`, `-c`, `-l` and `-p` apply to each named file once it has opened, not to whatever was
  active after the session restore; `-p` counts an ANSI document's code-page bytes (CLI-APP-1).
- `tessera-cli` takes a multibyte flag (`-é`) as an unknown one instead of crashing,
  `tessera text` reaches an untitled document by its name, and an app it starts gets
  `-openFoldersAsWorkspace` with its folders (CLI-TOOL-1).
- Overlapping `tessera-cli` launches keep each invocation's files. A cold launch applies its
  quote after opening its files, and a first-window failure returns a nonzero exit status
  (CLI-TOOL-1). Piped input and navigation commands wait for the first window during startup.

### Security

- Plugin debug logs record byte counts for stderr and malformed protocol records.
- macOS Console records plugin file permission decisions and expiry without document paths or text.
- Run diagnostics record byte counts and exit status. Program output stays out of Tessera's logs.

The reviews of this release (Codex rounds 1–5; chapter 01's threat model) drove these:

- **Every write through `safe_save`.** Document saves, Save a Copy As, Rename, Move to Trash,
  backups, Replace in Files and Projects, and the settings files go through the atomic, bound
  writer; Rename moves into the folder the panel picked, by descriptor.
- **Bound reads.** Every document read is bound to the file it read, and a session or workspace
  file opened as a document gets the 2 GB question and a capped read.
- **The settings door.** `session.xml`, snapshots, backups, `config.xml`, `shortcuts.xml`,
  `contextMenu.xml`, Function List rules, the UDL dialog and pi's agent files are read and
  written through `safe_save::settings::Root`, never through a link. Private files are staged in
  a private folder, owner-only, with inherited ACLs dropped.
- **Plugin approval scope.** A plugin's open is approved for that file's identity and that
  window only; a save or reload ends the approval; a stopped run's open never becomes the user's
  tab; a plugin's open of a session file opens it as a document, so the files it lists gain no
  approval.
- **pi file permissions and caps.** pi's agent files are written through the private writer.
  pi's stdin records, its stderr lines and one answer's bytes are capped; an answer over the cap
  is dropped, never truncated.
- **Backup permissions.** A backup takes its source's mode, group and ACL, set while the copy
  is still owner-only, never the umask's or an older backup's; a missing backup folder is made
  owner-only.
- **No folder content runs.** Reveal in Finder never opens a folder, so a bundle folder in a
  tree the user opened (`x.app`) is not launched (threat T1).
- **Install Command Line Tool** writes only at the place the save panel picked and replaces only
  that entry, never a folder or what a link points to.
- **Dependency advisories.** Each RustSec advisory in `Cargo.lock` has a recorded verdict; none
  is reachable. `SECURITY.md` and `docs/security/data-at-rest.md` describe the Rust app. The
  owner approved the data disclosure for the release on his Mac.
- `tessera-cli run` performs only commands that stay inside the editor, so Exit is refused.
  `shortcuts.xml` is trusted by its HMAC in `config.xml`, and a command runs from bytes rechecked
  right before the run.

### Known gaps

Commands left disabled, with their reasons (5 of 480):

- View > View Current File in > IE: Internet Explorer does not exist on macOS.
- View > Text Direction RTL and LTR: right-to-left needs GPUI text layout.
- ? > Update Tessera and Set Updater Proxy...: Notepad++'s updater is WinGUp (Windows); Tessera
  ships no updater and makes no unrequested network calls.

`config.xml` rows kept with no effect on macOS (44):

- `ToolBar` `fluentColor`, `fluentCustomColor`, `fluentMono` (3) and `DarkMode`'s six
  `*TbFluent*` rows: they recolour Notepad++'s own Fluent icon images, which Tessera does not
  ship.
- `DarkMode` `darkTabIconSet` and `lightTabIconSet`: the tabs' status icon image lists.
- `DarkMode` `customColorError` and `customColorLinkText`: they colour only Win32 controls
  Tessera lacks.
- `UserDefineDlg` (2): the UDL editor is a window, not a docked panel.
- `TrayIcon`, `MenuBar` (1 each): no tray, and the menu bar is the system's.
- `DialogFont` (2): dialogs use the system font.
- `multiInst pluginPanels`: a Tessera plugin runs in its own process and docks no panel.
- `ColorPickerCustomColors` (16): the system colour panel keeps its own.
- `virtualSpace`: Zed's carets are buffer positions and cannot lie past a line's end.
- `npcNoInputC0`: typing never inserts a C0 character, since AppKit and GPUI send control keys
  to commands.
- `MISC writeTechnologyEngine`, `saveDlgExtFilterToAllTypes`, `hideMenuRightShortcuts`: Windows'
  text renderers, the Windows Save dialog's "Append extension" box, and the ＋ ▼ ✕ items at the
  right of the Win32 menu bar.
- `ScintillaPrimaryView disableAdvancedScrolling`, `borderEdge`, `smoothFont`: a Windows touchpad
  workaround, a Win32 frame style, and ClearType.

`config.xml` rows kept with no effect yet (1):

- `MISC docPeekOnMap`: the Document Map is the active editor's own minimap and cannot show
  another document.

Rows that change nothing in Notepad++ either, or wait for the user (10):

- `DarkMode lightTabUseTheme`: Notepad++ reads it only in dark mode.
- `TagsMatchHighLight HighLightNonHtmlZone`: v8.9.9 reads and writes it, and nothing uses it.
- `ToolBar`'s icon set: Notepad++ draws `DarkMode`'s icon set for its mode and only writes this
  one at exit.
- `noUpdate` (4 rows): never acted on; there is no updater.
- `searchEngine` (2 rows): used only when the user runs Search on Internet.
- `shortcutsXmlHMAC`: kept byte for byte for the `shortcuts.xml` check.

Other gaps:

- The toolbar's icons are Zed's where one matches, else a text label; custom `.ico` icons
  (`ToolBarIcons icoFolderName`) are not loaded, since GPUI decodes an `.ico` with no size bound
  Tessera can set. The toolbar is one row cut off at the window's edge, where Notepad++'s rebar
  has a chevron.
- Vertical tabs keep their labels upright: GPUI draws no turned text.
- A system read-only file cannot be told apart from Tessera's read-only, so Read-Only is not
  greyed for it; macOS menus cannot check a submenu, so the parents Notepad++ checks carry no
  mark (CMD-STATE-1, CMD-CHECK-1).
- Go to Matching Brace and Select All In-between stay enabled when large-file mode skips brace
  matching. Copy is not kept enabled while the Find field has focus. A pasteboard change made in
  another app is picked up at the next caret move or activation (CMD-STATE-1).
- The first window always opens on the primary display, since `AppPosition` names no display.
- Under `multiInst`, Tessera writes one `session.xml` from every window, where Notepad++'s later
  instances write none. Under `multiInst` 1, a session loaded into an empty window is not written
  back to its file at exit (VIEW-INST-2).
- In snapshot mode, quit asks about unsaved Project Panel workspaces before it snapshots the
  documents, where Notepad++ backs them up first; a Cancel there leaves no new snapshot
  (PRJ-QUIT-1).
- `-export=functionList` and `-quickPrint` run hidden, but the Dock still shows the app while
  they run. `-qf=` reads at most 1 MiB of its file.
- Quick Look, App Intents and the Services entry work only once Launch Services registers the
  installed app; Tessera and its tests register nothing (ADR 0011).
- The agent's `tessera_find` is a literal search by decision (ADR 0021).
- Overlapping selections an indent makes are merged (Zed cannot hold them apart); Sort Lines In
  Locale Order uses macOS's localized compare.
- `tabCompactLabelLen` under 4 keeps the first characters, where Windows may show dots
  (unverified on Windows).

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
  security gate. Hardening K9: [ticket](docs/specs/hardening/k9-recreate-owner-only.md).
- A save puts the replaced file's ACL on the new bytes before writing them, not after. On a volume
  set to ignore ownership, macOS still enforces ACLs; before, a user denied by the file's ACL could
  read the bytes while they were staged. This narrows N4; on such volumes the ACL may still not be
  a reliable control (see VIEW-EXT-1 "Limits"). Hardening K10:
  [ticket](docs/specs/hardening/k10-acl-before-bytes.md).

## 0.2.0 — 2026-11-12

Verified (round 5 and its A4 live part) and released under the security gate's WAIVED verdict;
see the verification record.

Window chrome redesign, colours for every language Notepad++ knows (M4a), and the fixes of the
2026-11-10 audit. Verification record:
`archive/swift/docs/verification/2026-11-11-ui-m4a-fixes.md` (removed in 0.6.0; see tag `v0.5.0`).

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
