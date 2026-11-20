# 01 — Architecture

Decisions and their rejected alternatives are in [docs/adr/](../adr/); the stack is
[ADR 0011](../adr/0011-rust-on-zed.md). This chapter states the contracts every milestone builds on.

## Modules

```
crates/tessera   the app: our own main on Zed's workspace, editor, project and search crates
  ├─ main.rs       Zed bootstrap, Tessera's default settings, window-close and quit guards
  ├─ menus.rs      Notepad++'s menu bar, IDM command → Zed action or Tessera handler
  ├─ fs.rs         TesseraFs: Zed's Fs with save and write routed to safe_save
  ├─ ai_panel.rs   the AI panel on pi_rpc
  └─ plugins.rs    the plugin host, Plugins menu and Plugins Admin on plugin_rpc (10-plugins)
crates/npp_core  Notepad++ behavior as data and pure functions (menu table, later formats,
                 text operations, search semantics); no Zed, no GPUI
crates/safe_save the save writer of ENC-SAVE-1 (atomic, bound to the file that was read)
crates/pi_rpc    pi's RPC mode: one child process, JSONL, tools off
crates/plugin_rpc tessera-plugin/1: plugin folder, enable record, sandboxed child over JSON-RPC
```

One build system: Cargo through rustup with Zed's toolchain pin; `build.sh` assembles the `.app`.
The pure crates build and test without Zed in seconds; the app crate takes about 7 minutes cold.

## Boundaries

- Zed's crates are pinned and never edited (AGENTS.md). Tessera reaches them through their public
  API; where Notepad++ behaves differently and the API cannot express it, the difference is a
  recorded deviation until a vendored patch is justified (ADR 0011).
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
- Notepad++'s views map to Zed panes; "Move to Other View" and "Clone to Other View" are Zed's
  move and clone between panes. A clone shares the buffer (text and undo), as in Notepad++.

## Lifecycle rules

- Save goes through `safe_save` only (ENC-SAVE-1): a private staging folder, `renameatx_np`
  swap, metadata copied, the original untouched on failure, and the save bound to the file that was
  read (hardening K1). Zed's in-place writes are never used for a document.
- External change: Zed's worktree watches open files, reloads a clean buffer and marks a dirty one
  as conflicted; Notepad++'s rules (VIEW-EXT-1) are M2's. A reload binds the buffer to the file it
  read again (Zed reloads through `Fs::load_bytes`, which goes through `safe_save::read_bound`), but
  only once the buffer adopts that text: a reload Zed abandons for typing (ADR 0016) keeps the old
  binding. Until then the reload claims the file it read (ADR 0018). Each document keeps its own
  binding, so one file open in two windows binds each window to the bytes it shows.
  A conflicted buffer's *Overwrite* is refused by K1, since the file on disk is not the one that was
  read; the edits stay in the buffer for *Save As* or *Discard Edits*.
- Quit and window close ask about each unsaved document (Zed's `prepare_windows_to_quit`);
  Notepad++'s snapshot recovery (VIEW-SNAP-1) is M2's.
- Disk full, permission denied, file deleted while open: explicit errors, buffer kept.

## Concurrency

- GPUI runs every entity and all rendering on the main thread. Blocking work (the save writer,
  pi's pipes) runs on GPUI's background executor or on its own threads and reports back through
  channels; a result for a closed document is dropped.

## Commands

- One command path: menus (and later shortcuts, macros and plugins) name commands by Notepad++'s
  `IDM_*` id and number (`menuCmdID.h`), generated into `npp_core::menu`, so `shortcuts.xml` and
  macros round-trip without translation. Each id maps to a Zed action, a Tessera handler, or
  nothing (shown disabled); [command-coverage.md](command-coverage.md) is the current count.
- M0 keeps Zed's macOS key bindings. Notepad++'s shortcuts, mapped through
  [windows-mapping.md](windows-mapping.md), arrive with `shortcuts.xml` in M5.

## Settings location

`~/Library/Application Support/Tessera/` holds the same file tree as Notepad++'s
`%APPDATA%\Notepad++\`. Zed's own state (its settings, keymap and SQLite database) lives in
`~/Library/Application Support/Tessera/zed/`, so the user's own Zed setup is never read or written.
`TESSERA_DATA_DIR` moves Zed's state for tests, and the Notepad++ tree with it into its `npp`
folder, so a throwaway run reads and writes nothing of the user's.
`-settingsDir=<path>` arrives with M7.
