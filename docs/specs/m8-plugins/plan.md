# M8 — Plugins: plan

Brief: main session, 2026-11-18 (out-of-process plugins over JSON-RPC on stdio). Decision record:
[ADR 0020](../../adr/0020-out-of-process-plugins.md). Normative behavior:
[10-plugins.md](../../spec/10-plugins.md). Base: `feat/m5-commands` at 3e5d925.

## Seams

| Seam | Where | Why |
|---|---|---|
| Protocol, manifest, enable record, process | `crates/plugin_rpc` (new, pure: no Zed, no GPUI) | testable in seconds against shell-script plugins |
| Host calls a plugin makes | `plugin_rpc::HostCall` → `crates/tessera/src/plugins.rs` | one `match` on the main thread; the text calls use `commands::document_view` and `Documents::apply_view_edits` (one undo step, read-only refused) |
| Plugins menu | `menus::MenuState::plugins`, `menus::app_menus` | GPUI fixes items at `set_menus`, so plugin state changes go through `menus::refresh` |
| Plugin commands | `plugins::PluginCommand { plugin, index }` action | Notepad++'s `ID_PLUGINS_CMD` + n (`resource.h:457`) is a per-run number; Tessera names the item by plugin and position instead |
| Plugins Admin | `plugins::Admin`, a `dialog::open` modal | Enable, Disable, Remove; the online list stays off (no network) |
| Process start | `plugin_rpc::Plugin::start` under `/usr/bin/sandbox-exec` | the plugin is untrusted code (red team R1, R2) |
| Folder | `<settings>/plugins/<name>/plugin.toml`, `<settings>` = the parent of Zed's data folder | Notepad++'s `plugins\<name>\<name>.dll` (`PluginsManager.cpp:359-366`); `feat/m4-languages`'s settings door is not in this base, so reads are bounded and links are refused (ledger row) |

## Tickets

1. **ADR 0020 and 10-plugins.md.** The decision, the rejected dylib and WASM, the protocol.
2. **`plugin_rpc`: manifest and discovery.** `plugin.toml` (`name`, `executable`, `protocol`),
   bounded read (64 KiB), no symbolic link followed at any level, `Config` and `disabled` skipped
   (`PluginsManager.cpp:357-359`), names ≤ 63 bytes (`menuItemSize`, `PluginInterface.h:51`).
3. **`plugin_rpc`: enable record.** `plugins/Config/tessera-enabled.json` maps a plugin name to the
   SHA-256 of its executable. A plugin starts only when its folder is installed *and* its current
   executable's hash is the one the user enabled; a replaced binary is disabled until enabled again.
4. **`plugin_rpc`: the protocol client.** JSONL, JSON-RPC 2.0 shapes, `tessera-plugin/1`
   handshake (`initialize`), `getName`, `getFuncsArray`, `beNotified`, `messageProc`,
   `runCommand`; host calls answered by the caller. Caps: 4 MiB per record, 1,000 items, a
   per-request deadline after which the plugin is killed and every pending request fails.
5. **`plugin_rpc`: the sandbox.** Every plugin runs under a deny-default Seatbelt profile: reads
   allowed, writes only to `/dev/null`, no network, no Mach services (so no Launch Services or
   Apple Events to start something unsandboxed). Missing `sandbox-exec` refuses to start it.
6. **Sample plugin** `examples/plugins/upper`: Uppercase (selection → upper case through
   `replaceSelection`), Count (messageProc answer), Hang (never answers).
7. **Host in tessera.** Discovery at launch; each enabled plugin starts when the first window
   opens, never before and never when disabled; menu from `getFuncsArray`; notifications
   (ready, file opened, before save, saved, buffer activated, shutdown); crash or timeout →
   prompt naming the plugin, items disabled, Restart offered.
8. **Plugins menu and Plugins Admin.** Notepad++'s order (`PluginsManager.cpp:622-640`), Open
   Plugins Folder, Plugins Admin with Enable, Disable, Remove (to the Trash).
9. **Exit test.** The sample, built by the test, loads, appears in the menu, runs Uppercase as one
   undo step, receives notifications, is killed mid-request (Hang) with the editor still editing,
   unloads (Disable), reloads (Enable). Coverage regenerated; `./init.sh` green.

## Red team

- **R1 Plugin writes files behind Tessera's back** (adversarial: a plugin is arbitrary code with the
  user's rights). The protocol has no write call, and the Seatbelt profile denies `file-write*`
  except `/dev/null`; a plugin's only write path is `replaceSelection` into an open document, saved
  later through `safe_save`. Negative control: a script plugin that tries `touch`; positive
  control: the same script unsandboxed.
- **R2 Plugin reaches the network or escapes the sandbox** through a helper (`open`, Apple Events,
  XPC). `(deny default)` denies `network*` and `mach-lookup`; children inherit the profile.
  Negative control: `nc` to a listener the test opens, which sees no connection.
- **R3 Something starts a plugin the user did not enable.** A folder dropped into `plugins/` is
  installed, not enabled; enabling records the executable's hash, so a swapped binary does not
  start. The plugin cannot write the record (R1). Test: installed-not-enabled and swapped binary
  never spawn.
- **R4 Folder tricks.** A symbolic link for the folder, manifest or executable; an executable path
  outside the plugin folder (`../`, absolute); an oversized manifest. All refused, with tests.
- **R5 Hostile protocol peer.** Oversized record, endless record without LF, malformed JSON,
  unknown method, a response to no request, a flood of host calls. Record cap and line cap kill the
  plugin; unknown methods get a JSON-RPC error; deadlines kill a stuck plugin.
- **R6 Editor harm on crash.** The plugin is a child process: a crash closes its pipes, the host
  marks it crashed and disables its items; documents are untouched. Exit test kills it mid-request.
- **R7 Host call against a changed document.** `replaceSelection` goes through `apply_view_edits`,
  which refuses a read-only or changed document; offsets are Notepad++ view bytes, checked against
  the text length and char boundaries.
- **R8 Deadlock.** The host never blocks the main thread on a plugin: requests are awaited on
  futures; host calls arrive on a channel the main thread drains.

## Deviations from the brief

- "Starts each plugin lazily": an enabled plugin starts when the first window opens, because the
  Plugins menu is built from `getFuncsArray` and NPPN_READY must reach it; Notepad++ loads every
  plugin at startup (`Notepad_plus.cpp:540`). A disabled or crashed plugin never starts
  on its own.

## Residual risks and gaps (after implementation)

- The executable is hashed, then started by path: a process running as the user could swap it in
  between. Such a process already has the user's rights; recorded, not closed.
- A plugin may read files outside the home folder (system paths, other volumes) and start
  programs that inherit its sandbox; it cannot write or connect, so it can leak only through a
  host call the user sees (a document edit).
- Plugins Admin's dialog has no automated test; `enable`, `disable` and `remove`'s disable half are
  covered by the exit test, the Trash move is not (it would touch this Mac's Trash).
- A plugin's key binding stays bound after it is disabled; the item it names does nothing then.
