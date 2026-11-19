# ADR 0020 — Plugins are sandboxed child processes speaking JSON-RPC on stdio

Status: accepted, 2026-11-19 (main session's M8 decision of 2026-11-18). Numbered 0020 because
0001–0019 are taken across branches.

## Context

Notepad++ plugins are Win32 DLLs loaded into its process (`PluginsManager.cpp:130`). Each exports
`setInfo`, `getName`, `getFuncsArray`, `beNotified` and `messageProc`
(`PluginInterface.h:65-72`) and drives the editor with Win32 and Scintilla messages (`NPPM_*`,
`SCI_*`, `Notepad_plus_msgs.h`). None of that can load on macOS. Tessera keeps the plugin *model*
(a folder per plugin, a menu of functions, notifications, messages both ways) and drops the binary
interface.

## Decision

A plugin is any executable, in any language, in `<settings>/plugins/<name>/` with a `plugin.toml`
manifest. Tessera starts it as a child process and speaks `tessera-plugin/1`, JSON-RPC 2.0 records
one per line on stdin and stdout, with a handshake and the methods named after the entry points
(`getName`, `getFuncsArray`, `beNotified`, `messageProc`) plus `runCommand` for a menu item
(`PluginsManager::runPluginCommand`, `PluginsManager.cpp:644`). The plugin calls back a small
subset of NPPM (path, text, selection, replace the selection as one undo step, open a file, run a
menu command, show a message). [10-plugins.md](../spec/10-plugins.md) is the protocol.

**A plugin is untrusted code.**

- It runs under `/usr/bin/sandbox-exec` with a deny-default Seatbelt profile: it may read files and
  start programs (which inherit the profile), may write only `/dev/null` and its own pipes, and has
  no network and no Mach services, so it cannot ask Launch Services, Apple Events or another XPC
  service to act outside the sandbox. Its only write path is a host call that edits an open
  document, which reaches disk later through `safe_save` like any other edit. Without
  `sandbox-exec` no plugin starts.
- Nothing starts a plugin unless the user installed it (its folder exists) and enabled it in
  Plugins Admin. Enabling records the SHA-256 of the plugin's executable in
  `plugins/Config/tessera-enabled.json`; a changed executable is disabled until enabled again. The
  plugin cannot write that record (it has no write path).
- Every record is capped (4 MiB) and every request has a deadline; a plugin past it is killed and
  its menu items are disabled until the user restarts it.
- A plugin has at most 64 host calls unanswered, and a call counts until its reply, error or
  not, is written to its stdin. At most 256 records wait for its stdin; a plugin that lets the
  queue fill is not reading and is stopped, and the user is told once. Replies are serialized on
  the writer thread, not Tessera's UI thread.
- Forking is not limited per plugin: `RLIMIT_NPROC` counts every process of the user, so a
  plugin-sized limit would starve the user's other programs. The mitigation is the process
  group: a stop or a kill takes every child of the plugin with it.
- Its `PATH` is the login shell's, read as for pi ([ADR 0012](0012-pi-over-rpc.md)), so a script
  plugin finds its interpreter when Tessera was opened from Finder.

## Alternatives rejected

1. **A C-ABI dylib** (the strongest alternative: closest to Notepad++'s model, lowest latency, a
   direct port of a plugin's C code). Rejected: it runs in Tessera's address space, so a plugin
   crash kills the editor with its unsaved documents; unloading a library with Rust and GPUI state
   alive is unsound; the hardened runtime's library validation (ADR 0010) refuses unsigned
   libraries unless Tessera turns it off for every library; the ABI must be frozen for ever; and an
   in-process plugin cannot be sandboxed apart from the editor, so it could write any file.
2. **WASM through Zed's extension host.** Sandboxed, and the host is in Zed's crates. Rejected: it
   ties plugins to Zed's extension API and wasmtime version, which Tessera pins and cannot freeze,
   and Notepad++ plugin authors write native code.

## Consequences

- A plugin crash or hang never takes the editor down; unloading is a process exit.
- A Notepad++ plugin must be rewritten against `tessera-plugin/1`; no DLL is loaded.
- New local side effects, added to ADR 0011's list: an enabled plugin's process starts when the
  first window opens; `sandbox-exec` runs it; Plugins Admin writes `tessera-enabled.json` and
  moves a removed plugin's folder to the Trash.
- Seatbelt profiles (`sandbox-exec`) are deprecated in Apple's documentation but still shipped and
  used by Apple's own tools; if Apple removes them, plugins stop starting (fail closed) until
  another sandbox (an XPC service with App Sandbox entitlements) replaces it.
