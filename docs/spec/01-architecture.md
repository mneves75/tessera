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
  ├─ lifecycle.rs  Tessera's close and quit sequence, session and snapshots (ADR 0015)
  ├─ cli_server.rs the app side of tessera-cli's socket (MAC-CLI-1)
  ├─ ai_panel.rs   the AI panel on pi_rpc
  └─ plugins.rs    the plugin host, Plugins menu and Plugins Admin on plugin_rpc (10-plugins)
crates/npp_core  Notepad++ behavior as data and pure functions (menu and shortcut tables,
                 formats, text operations, search semantics); no Zed, no GPUI
crates/safe_save the save writer of ENC-SAVE-1 (atomic, bound to the file that was read) and
                 the settings door (every settings read and write, bound)
crates/pi_rpc    pi's RPC mode: one child process, JSONL, tools off
crates/plugin_rpc tessera-plugin/1: plugin folder, enable record, sandboxed child over JSON-RPC
crates/lexilla   Notepad++'s Lexilla 5.5.5, compiled unchanged, behind a safe API (ADR 0017)
crates/npp_regex Notepad++'s Boost regex search, compiled unchanged against a stand-in
                 Document (ADR 0013)
crates/uchardet  the uchardet copy Notepad++ vendors, compiled unchanged (ADR 0014)
crates/tessera_cli the agent CLI's protocol and the `tessera-cli` client (ADR 0021, MAC-CLI-1);
                 no Zed, no GPUI
```

One build system: Cargo through rustup with Zed's toolchain pin; `build.sh` assembles the `.app`.
The pure crates build and test without Zed in seconds; the app crate takes about 7 minutes cold.

## Boundaries

- Zed's crates are pinned and never edited (AGENTS.md). Tessera reaches them through their public
  API; where Notepad++ behaves differently and the API cannot express it, the difference is a
  recorded deviation until a vendored patch is justified (ADR 0011). A patch is a vendored copy
  under `vendor/zed/<crate>` plus its `.patch`, rebuilt and checked by `tools/vendor_zed.py`
  (ADR 0016, ADR 0018), with a row in `portability-ledger.csv`.
- Notepad++ semantics live in `npp_core` with their `path:line` citations and tests, so they can
  be tested without a window and reused by the oracle (14-conformance).

## Text and positions

- A Zed buffer holds UTF-8 text in a rope with `\n` line breaks; the file's line ending and
  encoding (with BOM) are buffer properties applied on save. This matches ADR 0006 (Tessera runs
  Notepad++'s UTF-8-system-code-page branches): a file's code page is converted to UTF-8 on load
  and back on save.
- Zed keeps one line ending per buffer (LF or CRLF). Notepad++ keeps CR-only files and mixed line
  endings as they are; that gap is M1's (ADR 0011, Consequences).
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
- External change: Zed's worktree watches open files, reloads a clean buffer and marks a dirty one
  as conflicted; Notepad++'s rules (VIEW-EXT-1) are M2's. A reload binds the buffer to the file it
  read again (Zed reloads through `Fs::load_bytes`, which goes through `safe_save::read_bound`), but
  only once the buffer adopts that text: a reload Zed abandons for typing (ADR 0016) keeps the old
  binding. Until then the reload claims the file it read (ADR 0018). Each document keeps its own
  binding, so one file open in two windows binds each window to the bytes it shows.
  A conflicted buffer's *Overwrite* is refused by K1, since the file on disk is not the one that was
  read; the edits stay in the buffer for *Save As* or *Discard Edits*.
- The File menu's closes, Quit and window close run Tessera's close sequence (ADR 0015,
  VIEW-CLOSE-1, VIEW-QUIT-1): each unsaved document gets Notepad++'s question, and closes Zed owns
  (the tab's button, middle click, the tab menu) are reworded through `set_prompt_builder`. Quit
  (`lifecycle::quit_then`) collects the session first; in snapshot mode (off by default) it
  snapshots every unsaved document, reads each payload back and writes the session, and asks
  nothing when all hold; otherwise Zed's `prepare_windows_to_quit` asks, and the session is
  written once it agreed. Closing the last window is Quit.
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
| Plugin processes | `plugin_rpc/src/spawn.rs`, `client.rs`: `posix_spawn`, `waitpid`, `kill` | `plugin_rpc` `client/tests.rs` (`a_plugin_inherits_only_its_three_pipes`) |
| pi | `pi_rpc/src/lib.rs`: extension folder by descriptor, `kill` | `pi_rpc` tests, `tests/isolation.rs` |
| CLI socket | `tessera_cli/src/lib.rs`: `confstr`, `getpeereid`, `fstatat`, `unlinkat`, `umask` | `tessera_cli` tests (`a_request_round_trips_over_a_0600_socket`, `a_socket_folder_others_can_enter_or_a_linked_one_is_refused`, `a_folder_swapped_in_after_the_check_keeps_its_entry`) |
| AppKit and Foundation | `tessera/src`: pasteboard, dates and locale, print view, Spotlight, quit event, `localtime_r` | `tessera` tests (`commands/binary.rs`, `commands/edit.rs`, `panels/clipboard_history.rs` `a_write_raises_the_change_count`) |
| Test-only | `npp_core/tests/stall_memory.rs` (a counting `GlobalAlloc` over `System`) | itself |

## Commands

- One command path: menus (and later shortcuts, macros and plugins) name commands by Notepad++'s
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
`-settingsDir=<path>` arrives with M7.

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
