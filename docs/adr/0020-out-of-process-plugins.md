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

- It runs under `/usr/bin/sandbox-exec` with a deny-default Seatbelt profile: it may start
  programs (which inherit the profile), may write only `/dev/null` and its own pipes, and has no
  network and no Mach services, so it cannot ask Launch Services, Apple Events or another XPC
  service to act outside the sandbox. Reads follow an allowlist (main session, 2026-11-19):
  `/System`, `/usr/bin`, `/usr/lib`, `/usr/libexec`, `/usr/sbin`, `/usr/share`, `/bin`, `/sbin`,
  `/Library/Frameworks`, `/Library/Apple` (the system roots, which also hold the dyld shared
  cache; `/usr` by its system folders only, since `/usr/local` is Homebrew's and the user's,
  audit 0.6.0), `/private/etc`, `/dev/null`, `/dev/random`,
  `/dev/urandom`, its private copy and `plugins/Config`, and two entries testing found the
  `upper` sample and a `/bin/sh` plugin need: the root folder itself (dyld reads it at start) and
  `/private/var/select/sh` (the link `/bin/sh` reads to choose its shell). Everything else is
  denied, `/private/tmp`, `/private/var/folders`, `/Users` (`/Users/Shared` included) and
  `/Volumes` among it; neither needed a temporary folder, so none is made. Programs start only
  from the system roots and its copy. A `Config` that is a link is refused, and login-`PATH`
  folders outside the system roots are neither readable nor on its `PATH`. It is started with `posix_spawn` and `POSIX_SPAWN_CLOEXEC_DEFAULT`,
  so it holds its three pipes and no other descriptor of Tessera's. Without `sandbox-exec` no
  plugin starts.
- Nothing starts a plugin unless the user installed it (its folder exists) and enabled it in
  Plugins Admin. Enabling copies the whole folder into a private store in Tessera's data folder
  (`<data>/plugins/<name>`, 0700, this user's; links and special files refused) and records the
  SHA-256 of the *copy's* tree, and for a script the `#!` interpreter, which must be the real
  absolute path (no link in it) of a file in the system roots, never `/usr/bin/env`, with its
  device, inode and SHA-256, in `plugins/Config/tessera-enabled.json`. The plugin runs only from
  its copy. Every start checks, under the lock Enable and Disable take to change a copy and right
  before the spawn, that the copy's tree hashes to the record, that the executable opens with no
  link anywhere in its path (`O_NOFOLLOW_ANY`) as the very file the hash read (device and
  inode), and that the interpreter is still the recorded file; a mismatch keeps it stopped until
  it is enabled again (main session, 2026-11-19). Code changed in the original folder after
  Enable never runs. The plugin cannot write its copy or the record (it has no write path);
  Disable deletes the copy.
- What the plugin can ask of Tessera is the authority table below; nothing in it gives a plugin
  more than its sandbox allows unless the user approves that one action.
- Every record is capped (4 MiB) and every request has a deadline; a plugin past it is killed and
  its menu items are disabled until the user restarts it. While the plugin waits on a Tessera
  prompt it caused (openFile's), the deadlines of the requests it was serving when the prompt was
  shown pause, and resume, moved later by that time, when the user answers; a request sent while
  the prompt is open keeps its own deadline. One such prompt per run at a time, held at most 10
  minutes: then the call fails with a "no answer" error and a later answer does nothing (main
  session, 2026-11-19).
- A plugin has at most 64 host calls unanswered, and a call counts until its reply, error or
  not, is written to its stdin. A refusal would be one reply more, so a call made with 64
  unanswered stops the plugin. At most 256 records or 64 MiB wait for its stdin, a reply weighed
  by the strings and values it holds until the writer has written it; a plugin that lets the
  queue fill either way is not reading and is stopped, and the user is told once. Replies are
  serialized on the writer thread, not Tessera's UI thread (audit 0.6.0: by count alone, 256
  `getText` replies of a large document were all held for a plugin that never read).
- Host calls are answered on the UI thread in turns: after 8 ms of work the loop gives the run
  loop back and resumes on its next turn, so a plugin's burst of pipelined calls cannot hold the
  editor. `getSelection` and `setSelection` map offsets from the buffer's rope and the document's
  breaks without copying its text; only `getText` copies it (audit 0.6.0).
- Forking is not limited per plugin: `RLIMIT_NPROC` counts every process of the user, so a
  plugin-sized limit would starve the user's other programs. The mitigation is the process
  group: a stop or a kill signals its members, and repeats the kill because a child being forked
  can miss the first one. The leader stays unreaped while the group drains, for up to two
  seconds after the leader's exit, so every signal targets the original group. A child that
  successfully moves to another group with `setsid` or `setpgid` escapes group stop.
- Its `PATH` is the login shell's, read as for pi ([ADR 0012](0012-pi-over-rpc.md)), keeping only
  the folders inside the system roots, so a script plugin finds a system interpreter when Tessera
  was opened from Finder.

### Authority of the host API

What a plugin can make Tessera do, beyond its sandbox, and what gates it. "Its documents" are an
explicit allow set: each buffer is marked when its project adds it, as the user's or, when a
plugin run's `openFile` is opening that path (recorded as pending before `open_abs_path`), as that
run's; a run also gets the buffers it was allowed. A buffer with no mark is refused to every
plugin. A run is one start, with an id never reused.

| Call | Authority | Gate |
|---|---|---|
| `getCurrentPath` | the active document's path, or an untitled tab's name | a path only for one of its documents, else refused as `getText` is; a tab with no file gives its name |
| `getText`, `getSelection` | read the active document | one of its documents, else refused |
| `setSelection`, `replaceSelection` | change the selection or the text in memory, one undo step | one of its documents; no call saves, but quit writes an untitled document as a new file (MAC-QUIT-1) |
| `openFile` | open any file Tessera can, and read it | a prompt naming the plugin by its folder and the resolved path: Allow once (this run gets the document that open reaches, even one another run opened), Allow for this session (the path, this run), or Deny; an answer that comes after the asking run stopped opens nothing; a file of `sessionExt` or `workspaceExt` opens as a document, never loading the files it lists |
| `menuCommand` | run a menu command | only an allowlist of commands that edit, select in or fold the active document in memory, on one of its documents, run on that editor entity and never on whatever has focus; saves, renames, Trash, reload, clipboard, other programs and URLs, settings and any app-wide or view toggle (whitespace, end of line, wrap, zoom), tab moves, Plugins Admin, closes and quit are refused by name |
| `showMessage` | show a prompt | answered at once; titled by Tessera, `Message from plugin "<folder>"`; the plugin's title and text only as secondary text, cleaned of control, format and separator characters (bidi overrides, line breaks) and capped at 64 and 1,024 characters; one dialog per run at a time, another call refused while it is open |
| notifications (`beNotified`) | learn of opened, saved and activated documents | a document's path only to a run for which it is one of its documents; another run gets `NPPN_BUFFERACTIVATED` with a null path and no `NPPN_FILEOPENED`, `NPPN_FILEBEFORESAVE` or `NPPN_FILESAVED` |
| keys (`getFuncsArray`) | bind a shortcut to its own item | must have Cmd, Ctrl or Alt, never another command's key; the user's key from the Shortcut Mapper (shortcuts.xml's `PluginCommand`) replaces it; unbound when it stops or is disabled |

### Residual risks

- A plugin reads the system roots and `/private/etc` (world-readable system files), the
  names in the root folder, which dyld needs, and an explicit allowlist of non-process `sysctl`
  keys (`hw.*`, `vm.*`, `machdep.cpu.*`, `security.mac.sandbox*`, `sysctl.proc_translated`, and
  named `kern.*` host metadata, excluding `kern.proc*` so `KERN_PROC_ALL` fails with `EPERM`).
  On macOS (Darwin 27.3.0), `KERN_PROCARGS2` argv reads for known same-UID PIDs are not gated
  by Seatbelt `sysctl-read` (environment variables are not returned); same-UID argv visibility
  is accepted as a residual alongside the no-network/no-write sandbox boundary.
- A plugin learns when the active document changes, and when the user saves or opens one of
  its documents, but not the path of any other document (2026-11-20, security review).
- A plugin may use all the CPU and memory it can, and fork without a per-plugin limit (below).
- A save, Save As or reload of a document ends every plugin run's claim on it, the opener's and
  every grant (2026-11-20, final review 6, main-session decision). Moving a claim to the file a
  save wrote raced with reloads and other writes, and each fix added a case; ending it has no
  race. The cost: a plugin that opened a document loses it at the user's next save, is not told
  its path in that save's `NPPN_FILESAVED`, and must ask again (a new prompt) to read it; a
  "Allow for this session" of the path ends too, at a save, Save As (both paths) or reload of a
  document there, even one that leaves the same file at the path (2026-11-20, final review 2).
- `openFile` binds the user's consent to a file's identity, not to the open Zed makes: Zed opens
  by path. Tessera narrows the window: after the answer it opens the path `O_RDONLY | O_NOFOLLOW
  | O_NONBLOCK`, requires the allowed regular file by `fstat`, and holds that descriptor until
  Zed's open completes; afterwards it checks the document's bound file again, and on a mismatch
  refuses and closes the tab the request made (never one the user had open). What remains
  (2026-11-20, final review 2): a process of the same user that swaps a FIFO or device in after
  the descriptor check and before Zed's own open can make that open block or touch the device,
  and a regular file swapped in then is read into memory before the refusal closes it; no plugin
  is granted it. Such a process already has the user's file access. Zed's `Fs` takes paths, so the
  open cannot be bound to the checked descriptor without patching Zed's buffer loading.
- A plugin's edit in memory reaches disk when the user saves, or at quit when the document is untitled
  (MAC-QUIT-1: a new file in the default folder, unasked); the user sees it in the document and
  can undo it, but may not notice it.
- Another program running as the user can change a plugin's private copy or its interpreter: the
  start check catches it at the next start, not while the plugin runs, and a swap in the moment
  between the last check and `sandbox-exec`'s own exec is not caught. `sandbox-exec` takes a
  path, not a descriptor, so the exec cannot be bound to the checked file; such a program can
  already run anything as the user.
- A buffer is the user's unless a plugin run's `openFile` is opening its path at the moment its
  project adds it: Tessera cannot tell which of its own open paths made a buffer, so the mark is
  taken from the pending opens. If the user opens that same path at that same moment, the
  buffer is the plugin run's: other plugins are refused it, the user is not affected.
- A script interpreter outside the system roots (Homebrew's under `/opt/homebrew` or
  `/usr/local`, a version manager's) cannot run a plugin: the sandbox cannot read it, so Enable
  refuses it.
- The private store and the plugins folder must be reachable with no link anywhere in their
  paths (`O_NOFOLLOW_ANY`); a data folder or settings folder under a link starts no plugin and
  writes no record.
- An open prompt stays on screen after its call fails with "no answer"; answering it then does
  nothing.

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
  first window opens; `sandbox-exec` runs it; Plugins Admin writes `tessera-enabled.json` (through a
  descriptor of the plugins folder opened with no link in its path) and moves a removed plugin's
  folder to the Trash from that same descriptor.
- New local side effect: Enable writes the plugin's private copy under `<data>/plugins`, and
  Disable deletes it.
- Seatbelt (`sandbox-exec`) is deprecated: its manual page says DEPRECATED. It is still present
  and works on macOS 27.3 (26C5047e), where these tests ran. If Apple removes it, plugins stop
  starting (fail closed: no `sandbox-exec`, no start) until another sandbox (an XPC service with
  App Sandbox entitlements) replaces it.
