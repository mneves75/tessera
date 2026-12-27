# 01 — Architecture

Decisions and their rejected alternatives are in [docs/adr/](../adr/); the stack is
[ADR 0011](../adr/0011-rust-on-zed.md). This chapter states the contracts every milestone builds on.

## Modules

```
crates/tessera   the app: our own main on Zed's workspace, editor, project and search crates
  ├─ main.rs       Zed bootstrap, Tessera's default settings, window-close and quit guards
  ├─ menus.rs      Notepad++'s menu bar, IDM command → Zed action or Tessera handler
  ├─ fs.rs         TesseraFs: the buffer writer every document save reaches (ADR 0018), and
  │                Zed's raw Fs mutations confined to Tessera's data and temp folders
  ├─ documents.rs  each document's Notepad++ format, binding, loads, reloads and saves (05, ADR 0018)
  │   ├─ external_change.rs  VIEW-EXT-1: Tessera's own file checks and Notepad++'s questions
  │   ├─ large_file.rs       VIEW-LARGE-1: the flag, its gates and the 2 GB question
  │   └─ open_as.rs          FILE-OPEN-EXT-1: sessionExt and workspaceExt files
  ├─ lifecycle.rs  Tessera's close and quit sequence, session and snapshots (ADR 0015)
  ├─ commands/     the Tessera handlers, one module per menu area (file, edit, view, search, …)
  ├─ keymap.rs, user_shortcuts.rs, shortcut_mapper.rs  keys and shortcuts.xml (CMD-KEY-1)
  ├─ highlight.rs, themes.rs, configurator.rs, udls.rs, udl_dialog/  Lexilla colours, themes,
  │                the Style Configurator and user-defined languages (ADR 0017)
  ├─ matching.rs, smart_highlight.rs, links.rs, edge.rs, edit_keys.rs, autocomplete.rs, marks.rs
  │                brace and tag matching, smart highlighting, links, the edge, Notepad++'s
  │                editing keys, auto-completion, marks (03-editing)
  ├─ find_window.rs, find.rs, find_in_files.rs, results.rs, incremental.rs  search (04-search)
  ├─ title.rs      the window title (VIEW-TITLE-1)
  ├─ panels/       Function List, Document List, Document Map, Folder as Workspace, Projects,
  │                Clipboard History, Character Panel (07-panels)
  ├─ preferences.rs, preferences_dialog.rs, localization.rs  config.xml applied, the dialog,
  │                nativeLang (08-preferences, 13-a11y-l10n)
  ├─ cli_server.rs the app side of tessera-cli's socket (MAC-CLI-1)
  ├─ ai_panel.rs, agent.rs  the AI panel on pi_rpc and agent mode's policy (ADR 0012, 0021)
  └─ plugins.rs    the plugin host, Plugins menu and Plugins Admin on plugin_rpc (10-plugins)
crates/npp_core  Notepad++ behavior as data and pure functions (menu and shortcut tables,
                 formats, text operations, search semantics); no Zed, no GPUI. Among them:
                 doc (formats, EOL), codepage, formats::{config, session, shortcuts, langs,
                 stylers, context_menu}, search::{…, settings}, brace, xml_tags, smart_highlight,
                 auto_insert, backup, large_file, tab_bar, file_state, url, function_list
crates/safe_save the save writer of ENC-SAVE-1 (atomic, bound to the file that was read) and
                 the settings door (every settings read and write, bound)
crates/pi_rpc    pi's RPC mode: one child process, JSONL, tools off
crates/plugin_rpc tessera-plugin/1: plugin folder, enable record, sandboxed child over JSON-RPC
crates/lexilla   Notepad++'s Lexilla 5.5.5 behind a safe API (ADR 0017 and portability ledger)
crates/npp_regex Notepad++'s Boost regex search, compiled unchanged against a stand-in
                 Document (ADR 0013)
crates/uchardet  the uchardet copy Notepad++ vendors (ADR 0014 and portability ledger)
crates/tessera_cli the agent CLI's protocol and the `tessera-cli` client (ADR 0021, MAC-CLI-1);
                 no Zed, no GPUI
crates/agentnotes the Markdown app on Zed, with preview, export and the shared editor commands
crates/notes_core pure Markdown, note and vault operations
crates/tessera_features the editor commands shared between both desktop apps
crates/agent_panel the opt-in ACP catalog, installation and agent panel
crates/run_workspace agent snapshots and reviewed changes
crates/tessera_ios_core the iOS text, encoding, search and file bridge over a C ABI
ios/TesseraIOS   SwiftUI document browser and editor with a UIKit text view
crates/shortcuts_text pure text operations for the App Intents extension over a C ABI; no Zed, no GPUI
```

Cargo uses Zed's toolchain pin through rustup. `build.sh` assembles Tessera.app,
`crates/agentnotes/bundle.sh` assembles Agents Notes.app and `ios/build_ios.sh` links the
Rust bridge into the Xcode project.

For each Tessera bundle the Swift compiler generates fresh App Intents metadata
and a matching object. It runs in an isolated directory with relative output
arguments so the directory name stays out of the module hash. Cargo gets a
stable path under the private Apple build directory keyed by the object bytes.
[Publication and validation](../formal/intent-object/README.md) happen before
Cargo starts. An existing entry is never overwritten. Removing the build
root between builds is safe.

The agent catalog request negotiates gzip on explicit refresh. Both the incoming body and
the expanded JSON are limited to 4 MiB. Local editing requires no catalog request.

On iOS, the browser serializes incoming files. Editing invalidates stale searches, and
a lossy save requires approval for one load generation and snapshot revision. A writer
for another revision cannot spend that approval. See [the state machines](../formal/README.md)
for the transitions, counterexamples and runtime assumptions.

## Boundaries

- Zed's crates are pinned and never edited (AGENTS.md). Tessera reaches them through their public
  API; where Notepad++ behaves differently and the API cannot express it, the difference is a
  recorded deviation until a vendored patch is justified (ADR 0011). A patch is a vendored copy
  under `vendor/zed/<crate>` plus its `.patch`, rebuilt and checked by `tools/vendor_zed.py`
  (ADR 0016, ADR 0018), with a row in `portability-ledger.csv`. Ten crates are vendored:
  `paths` (Zed's state under Tessera's folder), `language` (a reload never drops typed text),
  `project` (the buffer writer, and a git store that tracks no repository), `project_panel`
  (Folder as Workspace moves, copies and creates nothing; `isFawSymlinkAllowed`), `gpui` and
  `gpui_apple` (per-run font sizes and directional shaping), `ui` and
  `workspace` (tab tints, the tab bar's settings, the window title) and `editor` (link finder
  and bracket highlight off, the double-click and representation hooks, line-end marks, the wrap
  symbol, directional layout). `agent_servers` enforces the ACP protocol and refusal rules
  ([ADR 0022](../adr/0022-acp-agents.md)).
- Notepad++ semantics live in `npp_core` with their `path:line` citations and tests, so they can
  be tested without a window and reused by the oracle (14-conformance).

## Text and positions

- A Zed buffer holds UTF-8 text in a rope with `\n` line breaks; the file's line ending and
  encoding (with BOM) are buffer properties applied on save. This matches ADR 0006 (Tessera runs
  Notepad++'s UTF-8-system-code-page branches): a file's code page is converted to UTF-8 on load
  and back on save.
- The editor holds LF breaks only. `npp_core::doc::Format` keeps the file's EOL mode and every
  break whose bytes differ from it, so CR-only and mixed files save byte-exact where unedited
  (ENC-EOL-1, `crates/npp_core/src/doc.rs`).
- Notepad++'s positions (search results, macro parameters, session `startPos`/`endPos`) are byte
  offsets into the UTF-8 document; Zed's buffer offsets are the same unit. A conversion to UTF-16
  or characters happens only at an edge that needs it, with a test.

## Document model

```
Window (Zed MultiWorkspace)
  └─ Workspace: panes (Notepad++'s main view and sub view), each with tabs
       └─ Editor items over Zed Buffers (text, undo, line ending, encoding, language, dirty state)
```

- Zed owns text and undo. Tessera state holds metadata about documents, never their text.
- Notepad++'s views map to Zed panes, at most two; "Move to Other View" and "Clone to Other View"
  send the document to the other pane, made when there is none (VIEW-MOVE-1). A clone shares the
  buffer (text and undo), as in Notepad++.

## Lifecycle rules

- Save goes through `safe_save` only (ENC-SAVE-1): a private staging folder, `renameatx_np`
  swap, metadata copied, the original untouched on failure, and the save bound to the file that was
  read (hardening K1). Zed's vendored `project` hands each buffer save, with its buffer, to the
  writer `fs.rs` installs (`BufferWriter`, ADR 0018), which encodes the buffer's own text and
  format; a document's save never reaches `Fs::save` or `Fs::write`, which refuse a path an open
  document owns. Zed's other raw `Fs` mutations are confined to Tessera's data folder and the
  system temp folder, and one on a user file is refused.
- External change: Tessera checks each open file itself on window and tab activation and asks
  Notepad++'s questions (VIEW-EXT-1, `crates/tessera/src/documents/external_change.rs`); Zed's
  own watcher reload is refused at the load door unless that check armed it. A reload binds the buffer to the file it
  read again (Zed reloads through `Fs::load_bytes`, which goes through `safe_save::read_bound`), but
  only once the buffer adopts that text: a reload Zed abandons for typing (ADR 0016) keeps the old
  binding. Until then the reload claims the file it read (ADR 0018). Each document keeps its own
  binding, so one file open in two windows binds each window to the bytes it shows.
  A conflicted buffer's *Overwrite* is refused by K1, since the file on disk is not the one that was
  read; the edits stay in the buffer for *Save As* or *Discard Edits*.
- Every close of documents, the tab's button, middle click, double click and menu included, runs
  Tessera's close sequence (ADR 0015, VIEW-CLOSE-1): each unsaved document gets Notepad++'s
  question. Quit and window close run the same sequence as Close All over every window, or the
  one closing, then Zed's `prepare_windows_to_quit` or `close_window`, which ask in Zed's words
  only about a document still unsaved (VIEW-QUIT-1); quit, and a window close for its window,
  also ask about each unsaved Project Panel workspace after the documents (PRJ-QUIT-1). Quit (`lifecycle::quit_then`) collects the
  session first; in snapshot mode (off by default) it snapshots every unsaved document, reads
  each payload back and writes the session, and asks nothing when all hold; otherwise it asks
  `NoBackupDoSaveFile` through the same sequence,
  and the session is written once every question was answered. Closing the last window is Quit.
- Disk full, permission denied, file deleted while open: explicit errors, buffer kept.

## Concurrency

- GPUI runs every entity and all rendering on the main thread. Blocking work (the save writer,
  pi's pipes) runs on GPUI's background executor or on its own threads and reports back through
  channels; a result for a closed document is dropped.

## Unsafe code

Every `unsafe` block in `crates/` (the vendored C/C++ of `lexilla`, `npp_regex` and `uchardet`
aside) carries a `// SAFETY:` comment, and the workspace denies
`clippy::undocumented_unsafe_blocks`. Miri cannot run these blocks: each is a system call
or an Objective-C message (`openat`, `renameatx_np`, `fchmod`, ACLs, `posix_spawn`, `kill`,
sockets, `umask`, AppKit and Foundation), which Miri does not interpret on macOS. The real
calls run under the tests instead:

| Area | Unsafe code | Tests that run it |
| --- | --- | --- |
| Save writer | `safe_save/src/lib.rs`, `sys.rs`: descriptors, stage, swap, ACLs, flags, creation date, volume capacity | `safe_save` `tests.rs` (`k2_*`, `k7_*`, `k9_*`, `k10_*`, `enc_save_1_*`) |
| Bound walks | `safe_save/src/within.rs`: `mkdirat`, `symlinkat`, `renameat`, `unlinkat`, listings | `within.rs` `walks_never_follow_links_and_stay_in_their_roots`, `safe_save` tests |
| Settings door | `safe_save/src/settings.rs`, `settings_checker.rs` | `settings_checker.rs` tests |
| Plugin processes | `plugin_rpc/src/spawn.rs`, `client.rs`, `folder.rs`: `posix_spawn`, `waitpid`, `kill`, `acl_set_fd`; `tessera/src/plugins/audit.rs` + `audit.c` | `plugin_rpc` `client/tests.rs` (`a_plugin_inherits_only_its_three_pipes`), `folder::tests::*` |
| pi | `pi_rpc/src/lib.rs`: extension folder by descriptor, `kill` | `pi_rpc` tests, `tests/isolation.rs` |
| CLI socket | `tessera_cli/src/lib.rs`: `confstr`, `getpeereid`, `fstatat`, `unlinkat`, `umask` | `tessera_cli` tests (`a_request_round_trips_over_a_0600_socket`, `a_socket_folder_others_can_enter_or_a_linked_one_is_refused`, `a_folder_swapped_in_after_the_check_keeps_its_entry`) |
| App Intents FFI | `shortcuts_text/src/lib.rs` (C ABI buffers), `tessera/src/shortcuts_host.rs` (callback bridge) | `build.sh` release link, `tools/apple_tests.sh` (`Containing.swift`, `SessionPreview.swift`); `shortcuts_text` FFI has no standalone Rust unit tests yet |
| AppKit, CoreText and Foundation | `tessera/src`: pasteboard, dates and locale, print view, Spotlight, quit event, `localtime_r`, `services.rs`, `themes.rs` (CoreText/CF face & trait catalog), `configurator/{color_panel,font_panel}.rs`, `commands/native_file_panel.rs`, `find_window.rs`, `app_position.rs`, `menus.rs`, `fs.rs` | `tessera` tests (`commands/binary.rs`, `commands/edit.rs`, `panels/clipboard_history.rs` `a_write_raises_the_change_count`, `npp_core::theme::tests`) |
| Test-only | `npp_core/tests/stall_memory.rs` (a counting `GlobalAlloc` over `System`) | itself |

## Commands

- One command path: menus, shortcuts, macros, plugins and `tessera-cli run` name commands by Notepad++'s
  `IDM_*` id and number (`menuCmdID.h`), generated into `npp_core::menu`, so `shortcuts.xml` and
  macros round-trip without translation. Each id maps to a Zed action, a Tessera handler, or
  nothing (shown disabled); [command-coverage.md](command-coverage.md) is the current count.
- Zed's key bindings are cleared. Tessera's base layer (`keymap-base.json`) and Notepad++'s menu
  keys, mapped through [windows-mapping.md](windows-mapping.md), are bound to their commands, with
  the changes of the user's `shortcuts.xml` applied (`keymap.rs`, CMD-KEY-1). `shortcuts.xml` is
  read through the settings door, seeded when missing, and written back by the Shortcut Mapper
  (`user_shortcuts.rs`, [02-formats/shortcuts.md](02-formats/shortcuts.md), ADR 0019).

## Settings location

`~/Library/Application Support/Tessera/` holds the same file tree as Notepad++'s
`%APPDATA%\Notepad++\`. Zed's own state (its settings, keymap and SQLite database) lives in
`~/Library/Application Support/Tessera/zed/`, so the user's own Zed setup is never read or written.
`TESSERA_DATA_DIR` moves Zed's state for tests, and the Notepad++ tree with it into its `npp`
folder, so a throwaway run reads and writes nothing of the user's.
`-settingsDir=<path>` (`winmain.cpp:769-778`, `Parameters.cpp:1405-1423`) makes `<path>` the
Notepad++ tree for the whole run: `config.xml`, `session.xml`, `langs`, `stylers.xml` and
`themes/`, `shortcuts.xml`, the UDLs and the default `backup/` folder all go there, each through
the settings door rooted at it (`main.rs` `folders`). The path is resolved once, so a link on it
(`/tmp`) reaches the door as the folder it names. Only existence is checked, as
`doesDirectoryExist` does: a missing path, or one that is no folder, gets Notepad++'s "Invalid
directory" message in the first window and the default tree (`:1410-1417`); a folder Tessera
cannot write is used, each failed write said as for the default folder. Zed's state and the
plugins stay with the default tree: Notepad++ keeps its plugins in its install folder and their
`Config` under `%APPDATA%`, both set before `-settingsDir` is read (`Parameters.cpp:1333-1365`).

## Threat model

Decided 2026-11-20 by the main session. It applies to every fix round from review 3 onward.

### In scope: the attacker can

- **T1 — Shape what Tessera reads.**
  - The bytes of any file the user opens: documents, session.xml, shortcuts.xml, langs/UDL/theme
    XML in the Notepad++ folder, and dropped files.
  - Any link inside those files.
- **T2 — Run as a plugin.** A plugin is untrusted code (ADR 0020). It speaks only the plugin
  protocol. It can race its own requests against the user's actions (save, reload, close) and
  against its other requests.
- **T3 — Be another local user (not admin).** They can read anything whose mode bits or ACL let
  them, including a window while a file is being created. Snapshots, session.xml, settings files
  and pi's settings must never become readable to them, even for a moment.
- **T4 — Take the model's output.** pi's replies are untrusted text (ADR 0012).

### Out of scope: accepted and recorded

- **O1 — Any process running as the same user.** It can already read and write every file the
  user can. That covers swapping files, folders or ancestor symlinks in Tessera's own data folder
  or the user's folders, editing pi's agent folder (`models.json`, `settings.json`), or editing
  Tessera's settings. ADRs 0012, 0018, 0020 and 0021 already accept this. A finding that needs such
  a process is recorded as residual, not fixed.
- **O2 — Admin or root, the kernel, and physical access.**
- **O3 — The user acting on purpose.** That includes Run commands they typed and links they chose
  to open after the prompt.

### Rules

- Each P1 fix ships with a test that reproduces the attack and fails on the parent commit.
- Each out-of-scope finding gets one line in the ADR that owns the area, naming O1, O2 or O3.
