# 10 — Plugins

Tessera keeps Notepad++'s plugin model and replaces its binary interface with `tessera-plugin/1`,
a JSON-RPC protocol to a sandboxed child process ([ADR 0020](../adr/0020-out-of-process-plugins.md)).
Code: `crates/plugin_rpc` (protocol, folder, process) and `crates/tessera/src/plugins.rs` (host,
menu, Plugins Admin). Sample: `examples/plugins/upper`. Notepad++ sources are at tag v8.9.9 under
`PowerEditor/src/`.

## PLUG-DIR-1 — The plugins folder

`<settings>/plugins/<name>/plugin.toml`, where `<settings>` is Tessera's settings folder (the
parent of Zed's state folder, or a throwaway `TESSERA_DATA_DIR`'s `npp` folder, 01-architecture). Notepad++ loads `plugins\<name>\<name>.dll` and
skips `Config` and `disabled` (`MISC/PluginsManager/PluginsManager.cpp:357-366`); Tessera skips
the same names (and dot folders). The manifest:

```toml
protocol = "tessera-plugin/1"   # required, exactly this
executable = "upper"            # a path inside the folder: no "..", not absolute
description = "…"               # optional
```

Every read is bounded (manifest 64 KiB, enable record 1 MiB, executable hashed up to 512 MiB) and
no symbolic link is followed: not the plugins folder, a plugin folder, a folder on the way to the
executable, the manifest or the executable. A folder that fails is listed in Plugins Admin with
its reason and never starts. A folder name is 1–63 bytes (`menuItemSize`,
`MISC/PluginsManager/PluginInterface.h:51`). A plugin is installed by copying its folder in, by
hand (*Open Plugins Folder*, `NppCommands.cpp:3488-3496`, which Tessera performs, making the
folder when missing) or with *Settings › Import › Import plugin(s)...*
(`IDM_SETTING_IMPORTPLUGIN`, `NppCommands.cpp:3429-3447`). Notepad++'s import copies each chosen
DLL into `plugins\<name>\` (`addNppPlugins`, `Notepad_plus.cpp:7298-7343`) and asks for a
restart. Tessera's asks for folders, several at once; each must be a valid plugin whose name the
folder lists (not a dot name, `Config` or `disabled`), and is read whole under the enable bounds
with no link followed: a link or special file anywhere in it refuses it before anything is
written. Each subfolder is entered by descriptor from its parent (`openat` with `O_NOFOLLOW`, as
Find in Files walks, 04-search.md), so one swapped for a link after its listing is refused, and
every file is opened non-blocking and must be regular, so a FIFO named `plugin.toml` is an error at
once, not an import stuck on the UI thread. It is copied to `plugins/<name>` through the settings door (03-editing.md): the folder
is made there and must be new, so an installed name is refused and left as it was; each entry
goes in by an exclusive rename, executables keeping an execute bit, the manifest last, so a copy
cut short is listed as not valid. The imported plugin is listed disabled; an enable record left
for its name (a folder deleted outside Tessera) is dropped with its private copy; nothing starts
until the user enables it in Plugins Admin (PLUG-ENABLE-1). The command names Plugins Admin in
place of the restart message, and `tessera-cli run` refuses it. Tests: `folder::tests::*`,
`import_copies_a_plugin_folder_and_refuses_links_and_taken_names`,
`an_imported_plugin_is_listed_disabled_and_starts_nothing`,
`an_executable_seed_can_run_and_keeps_what_is_there`.

## PLUG-ENABLE-1 — Installed is not enabled

A plugin starts only when installed and enabled. Enabling (Plugins Admin) copies the plugin's whole
folder into a private store, `<data>/plugins/<name>` in Tessera's data folder (0700, this user's;
a link or special file in the folder is refused; at most 10,000 entries and 512 MiB; the copy and
its hash run off the UI thread, a Disable meanwhile drops them and a second Enable is refused,
tests `enable_hashes_off_the_ui_thread`, `a_disable_during_enable_wins`), then records
in `plugins/Config/tessera-enabled.json` (folder name → `{tree, interpreter}`, written through
the settings door Tessera opens on the plugins folder at start-up, `safe_save::settings::Root`: a
new file renamed over the old, by descriptor, so a folder moved in at the path later gets nothing;
test `the_enable_record_goes_through_the_door_opened_at_start_up`) the SHA-256 of the copy's tree (each entry's path, kind, executable bit
and bytes), never the original's, and for a script the interpreter its `#!` line names, which must
be the real absolute path of a file in the system roots (no link in it, never `env`), recorded
with its device, inode and SHA-256. The plugin runs only from its copy: at each start, under the
store lock and right before the spawn, the copy's tree is hashed again, the executable must open
with no link in its path as the file the hash read, and the interpreter must still be the
recorded file; a mismatch keeps it stopped, with the reason in Plugins Admin, until the user
enables it again. Changes to the original folder run only after the
user enables it again. Disable deletes the copy. A damaged record enables nothing. Notepad++ loads every
DLL in the folder and deactivates by moving a plugin to `plugins\disabled`
(`PluginsManager.cpp:357-359`); Tessera's opt-in is a deviation for untrusted code (ADR 0020).
Tests: `enabling_copies_and_binds_the_tree`, `a_script_interpreter_is_a_system_path`,
`an_interpreter_swapped_after_enable_is_refused`,
`approval_binds_the_code`, the exit test's first check.

## PLUG-PROC-1 — The process

- Started by `/usr/bin/sandbox-exec` with a deny-default profile: reads only from an allowlist,
  the system roots (`/System`, `/usr/bin`, `/usr/lib`, `/usr/libexec`, `/usr/sbin`, `/usr/share`,
`/bin`, `/sbin`, `/Library/Frameworks`, `/Library/Apple`; never `/usr/local`, Homebrew's and the
user's, so an interpreter there is refused like any outside them),
  `/private/etc`, `/dev/null`, `/dev/random`, `/dev/urandom`, the root folder itself (dyld),
  `/private/var/select/sh` (`/bin/sh`), the plugin's private copy and `plugins/Config` (a
  `Config` that is a link is refused); programs start only from the system roots and the copy,
  and inherit the profile; writes only to `/dev/null`; `sysctl-read` is restricted to an explicit
  non-process allowlist (excluding `kern.proc*`); no network; no Mach services. Without
  `sandbox-exec` nothing starts.
- Started with `posix_spawn` and `POSIX_SPAWN_CLOEXEC_DEFAULT`: its three pipes are its only
  descriptors; default signal handling, empty signal mask.
- Environment cleared, then `PATH` (the login shell's, ADR 0012, keeping only its folders inside
  the system roots), `HOME`, `LANG`, `TESSERA_PLUGIN_DIR` (the private copy); working folder the
  private copy; its own process group, so a kill takes its children too. A child the plugin is
  forking as the group is killed can miss the signal, so the host repeats the kill every 10 ms
  until only the exited leader remains. The host also cleans up the group when the leader exits
  on its own. It observes the leader's exit with `waitid(WNOWAIT)` and keeps the process group
  ID reserved while it drains. The exit report waits for stdout to close and for the leader to
  be the only member left. After two seconds of group cleanup, the host logs a sample of the
  remaining members and reaps the leader. It sends no more group signals after the reap.
- A plugin that closes its stdout but keeps running is killed two seconds later.
- Stderr is drained and only its byte count is logged. Debug logs for malformed protocol records
  and rejected shortcut keys omit the submitted text.
- Started when the first window opens (Notepad++ loads plugins at startup, `Notepad_plus.cpp:540`),
  or when enabled. Disable closes stdin and kills the group if it is still alive after 100 ms.
  At quit, running plugins receive NPPN_SHUTDOWN and pending launches are cancelled. All spawned
  plugins, including those in the handshake, have their stdin closed and share one 100 ms grace
  period. After that grace the host kills every remaining group.

Tests: `the_sandbox_denies_writes_home_reads_and_network` (with its unsandboxed positive control),
`a_home_path_folder_is_not_readable`, `reads_outside_the_allowlist_are_denied` (with its
unsandboxed positive control), `a_linked_config_folder_is_refused`,
`a_plugin_inherits_only_its_three_pipes`, `no_sandbox_no_start`,
`a_plugin_that_closes_its_output_is_killed`,
`a_stuck_plugin_is_killed_at_its_deadline`,
`a_reaped_leader_does_not_stop_request_deadlines`,
`a_stopped_leader_is_not_an_exit_report`,
`shutdown_removes_the_group_when_the_leader_exits_on_eof`,
`no_group_kill_follows_the_reap`,
`an_unreapable_member_only_delays_exit_for_the_group_grace`,
`shutdown_preserves_a_clean_exit_while_the_group_drains`,
`disable_cancels_the_spawn_of_a_pending_launch`,
`quit_gives_running_plugins_one_shared_grace`,
`quit_stops_a_plugin_waiting_in_initialize`.

## PLUG-RPC-1 — Records and the handshake

One JSON-RPC 2.0 object per LF-terminated line, UTF-8, at most 4 MiB; a longer record kills the
plugin. Tessera's requests, in order at start:

| Method | Params | Result | Notepad++ |
|---|---|---|---|
| `initialize` | `{protocol, host, hostVersion}` | `{protocol}`, which must be `tessera-plugin/1` | `setInfo` (`PluginInterface.h:65`) |
| `getName` | `{}` | `{name}` (cut to 63 bytes) | `getName` (`:66`) |
| `getFuncsArray` | `{}` | `{items: [...]}`, at most 1,000 | `getFuncsArray` (`:67`) |
| `runCommand` | `{index}` | anything | `_pFunc`, `runPluginCommand` (`PluginsManager.cpp:644`) |
| `messageProc` | `{message}` | anything | `messageProc` (`PluginInterface.h:69`) |

A host call dispatched before its run becomes Running receives a JSON-RPC error (`-32000`).

An item is `{"separator": true}` (a null `_pFunc`, `PluginsManager.cpp:582-586`) or `{name,
shortcut?, checked?}` (`FuncItem`, `PluginInterface.h:53-60`); `shortcut` is `{ctrl, alt, shift,
key}` (`ShortcutKey`, `:43-49`) with `key` one letter or digit or `F1`–`F24`, else ignored. A
name's control characters become spaces and it is cut to 63 bytes. Tests:
`hello_reads_the_name_and_items_and_shutdown_ends_it`, `another_protocol_is_refused_and_killed`,
`a_host_call_during_initialize_gets_an_rpc_error`,
`func_items_follow_the_func_item_rules`.

## PLUG-RPC-2 — Deadlines

Every request has a deadline (5 s); past it the plugin's process group is killed if its leader
is still unreaped, and every pending request fails. Deadlines still apply while stdout remains
open after the reap. Notepad++ has none: a hung DLL hangs the editor. While the plugin waits on a
Tessera prompt it caused (openFile's), the deadlines of the requests pending when the prompt was
shown pause; when the user answers they resume, each moved later by the time the prompt was
open. A request sent meanwhile keeps its own deadline. One such prompt per run at a time; after
10 minutes unanswered the call fails with a "no answer" error and a later answer opens nothing.
A plugin has at most 64 host calls unanswered, a refused one included, until its reply is
written; a call made with 64 unanswered stops the plugin, since its refusal would be the 65th.
At most 256 records or 64 MiB (a reply's strings and values, counted until it is written) wait
for its stdin, and a plugin that lets them pile up is stopped. Tessera answers host calls on the
UI thread in turns of at most 8 ms, giving the run loop back between turns, so a burst of
pipelined calls never holds the editor; `getSelection` and `setSelection` map offsets without
copying the document, only `getText` copies it. Tests:
`a_stuck_plugin_is_killed_at_its_deadline`, `a_hold_pauses_the_deadline`,
`a_hold_covers_only_the_requests_pending_when_it_began`, `a_hold_ends_at_its_maximum`,
`a_prompt_pauses_the_plugins_deadline`, `an_unanswered_prompt_fails_the_call`,
`a_call_past_the_cap_stops_the_plugin`, `a_plugin_that_does_not_read_is_stopped`,
`replies_a_plugin_does_not_read_are_bounded_by_bytes`,
`a_burst_of_host_calls_yields_every_eight_milliseconds`,
`selection_calls_copy_no_document_text`.

## PLUG-NOTIFY-1 — Notifications

`beNotified` is a JSON-RPC notification (no `id`) with `{name, code, path}`, `NPPN_FIRST` = 1000
(`Notepad_plus_msgs.h:1092`):

| Name | Code | Sent when | Notepad++ |
|---|---|---|---|
| `NPPN_READY` | 1001 | the plugin has started | `Notepad_plus_Window.cpp:356` |
| `NPPN_FILEOPENED` | 1004 | a file opens as a tab | `NppIO.cpp:506` |
| `NPPN_FILEBEFORESAVE` | 1007 | the save door starts a save | `NppIO.cpp:700` |
| `NPPN_FILESAVED` | 1008 | a buffer is saved | `NppIO.cpp:710` |
| `NPPN_SHUTDOWN` | 1009 | Tessera quits, or the plugin is disabled | `NppBigSwitch.cpp:3009` |
| `NPPN_BUFFERACTIVATED` | 1010 | the active tab changes | `Notepad_plus.cpp:7060` |

Before-save is a notification only: the save's bytes are taken right after, so an edit a plugin
makes in reply is not in that save. Test: the exit test.

A notification about a document names it only to a run for which it is one of its documents
(below, ADR 0020): another run gets `NPPN_BUFFERACTIVATED` with `path: null` and none of
`NPPN_FILEOPENED`, `NPPN_FILEBEFORESAVE` and `NPPN_FILESAVED`. Notepad++ sends every plugin the
buffer id (`Notepad_plus.cpp:7060`, `NppIO.cpp:506`), which its plugins turn into a path;
Tessera's plugins are untrusted. Test: `notifications_name_only_documents_the_run_may_read`.

## PLUG-HOST-1 — Host calls

A plugin calls Tessera with a JSON-RPC request; an unknown method gets `-32601`, bad params
`-32602`. Text offsets are bytes of the document as Notepad++ holds it, each break with its own
bytes (`commands::document_view`); an offset inside a CR LF or off a character boundary is refused.

| Method | Params | Notepad++ |
|---|---|---|
| `getCurrentPath` | — | `NPPM_GETFULLCURRENTPATH` (`Notepad_plus_msgs.h:1058`): the path only of one of its documents, else refused as `getText` is; an untitled document's tab name (an editor of one buffer with no file); "" for any other item with no path, such as a tab that is no editor or a multi-buffer (`the_current_path_is_gated_like_the_text`, `the_current_path_of_an_item_that_is_no_document_is_empty`) |
| `getText` | — | `SCI_GETTEXT` |
| `getSelection` | — → `{start, end}` | `SCI_GETSELECTIONSTART`, `SCI_GETSELECTIONEND` (main selection) |
| `setSelection` | `{start, end}` | `SCI_SETSEL` (anchor, caret) |
| `replaceSelection` | `{text}` | `SCI_REPLACESEL`: one undo step through `Documents::apply_view_edits`, refused for a read-only document; the text's breaks keep their bytes; caret after it |
| `openFile` | `{path}` (absolute) | `NPPM_DOOPEN` (`Notepad_plus_msgs.h:592`), after the user allows it |
| `menuCommand` | `{id}` | `NPPM_MENUCOMMAND` (`Notepad_plus_msgs.h:386`), through the command funnel, allowlisted commands only |
| `showMessage` | `{title?, text}` | the plugin's own `::MessageBox`; answered at once; titled `Message from plugin "<folder>"`, the plugin's title as secondary text in printable ASCII (every other character percent-encoded, 64 at most), its text after it with control, format and separator characters removed, 1024 at most (`a_message_is_titled_by_tessera`, `a_self_reported_name_is_printable_ascii_and_capped`, `a_message_body_is_cleaned_and_capped`); the folder and the plugin's self-reported name in every prompt follow the same ASCII rule; one open per run, another refused meanwhile (`one_message_at_a_time`) |

A plugin is untrusted (ADR 0020): every call is gated so it gets no more than its sandbox allows
unless the user approves that one action. ADR 0020's authority table is normative; in short:

- *Its documents* are an explicit allow set: a buffer is marked when its project adds it, as the
  user's, or as a run's when that run's `openFile` is opening its path (recorded as pending
  before the open, so the moment Zed shows the tab is already closed to other plugins); a run
  also gets the buffers it was allowed. A buffer with no mark is refused (a run is one start,
  with an id never reused). `getText`, `getSelection`,
  `setSelection`, `replaceSelection`, `menuCommand` and a file's `getCurrentPath` act only on its
  documents; on any other they are refused with one message.
- `openFile` resolves the path and asks first, naming the plugin by its folder (its own name, cut
  to 64 allowed characters, only as detail): *Allow once* (this open; the run gets the document
  it reaches, even one another run opened), *Allow for this session* (this path, this run) or
  *Deny*. While its prompt is open, pending requests from the same run are refused before
  any path lookup. Buttons are ordered `["Cancel", "Allow once", "Allow for this session", "Deny"]`
  so Return triggers no granting button, Escape triggers Cancel (refusal), and initial keyboard
  focus (Spacebar) rests on Deny (Zed v1.28.1, `crates/gpui_macos/src/window.rs:1740–1784`). An
  answer given after the asking
  run stopped opens nothing. The resolved path is
  shown as the link prompt shows a link (CFG-DEV-8, `links::shown`): printable ASCII as it is,
  every other character percent-encoded byte by byte, a line saying the path holds hidden
  characters when any was encoded, and past 300 characters its first 200 and last 80 with the
  middle cut and a line saying so, so a bidi override (U+202E) or filler in a file name cannot
  make it read as another file. Test `the_open_prompt_shows_the_path_in_printable_ascii`.
  What is allowed is the file
  the prompt names, by identity (device and inode, read when the prompt is shown, a link at the
  last name not followed): the open is granted only when the document it reaches is bound to that
  file. After the answer and before Zed's open, the path is opened `O_RDONLY | O_NOFOLLOW |
  O_NONBLOCK` and `fstat`ed: it must be that regular file, and the descriptor is held until Zed's
  open completes, so a FIFO or device swapped in after the `lstat` is refused before Zed touches
  it (final review 2; `a_fifo_swapped_in_after_consent_never_reaches_zed`). The identity is
  checked again once Zed has opened the path. Another file at the path by then is refused and
  granted to no run; the tab the plugin's request made is closed, and a document the user already
  had open stays (final review 6 and 2; `consent_grants_only_the_file_the_user_allowed`,
  `a_swap_during_the_open_closes_what_the_request_opened`,
  `a_mismatch_never_closes_the_users_document`). A path allowed
  for the session keeps the identity it was allowed with, and is asked again once another file is
  at the path, and once any document at that path is saved, saved as (the path it left and the
  one it wrote) or reloaded, even when the same file stays there (final review 2;
  `a_reload_ends_the_session_approval_of_the_same_file`, `a_save_ends_the_session_approval`).
  Before the prompt the path is only
  looked at (`lstat`), never opened: anything but a regular file (a FIFO, a device, a socket, a
  link), or a path that does not resolve, is refused without a prompt, always with the same
  `not allowed`, so a plugin learns nothing about the path
  (`open_file_refuses_what_is_not_a_regular_file_before_asking`). The run that opened a
  document, and every run granted it, keep it only while the document is bound to the allowed
  file, and any save, Save As or reload of the document ends every run's claim on it: a run that
  still needs it asks again through the prompt, and a claim never moves to the file a save wrote
  (ADR 0020; `a_save_ends_the_grant_and_the_plugin_asks_again`,
  `a_reload_onto_another_file_ends_the_grant`,
  `save_as_elsewhere_takes_the_document_from_the_plugin`).
- Plugin file grants, session approvals, non-approvals, scope expiry and saved enablement changes
  are recorded in the macOS unified log. Filter subsystem `com.mneves.tessera` and category
  `plugin-permissions`. macOS adds the time and process origin. Each record carries the local
  user ID, percent-encoded plugin folder name, run ID, action and count. A run ID of zero marks a
  saved enablement change. The log omits document paths and text.
- `menuCommand` runs only `PLUGIN_COMMANDS`, commands that edit, select in or fold the active
  document in memory, and runs them on that document's editor: a command Zed performs is called
  on the editor entity the gate checked, never dispatched to the focused element (Undo with the
  Incremental Search field focused undoes the document), and no app-wide or view setting (Show
  Whitespace, Show End of Line, wrap, zoom) or tab order is reachable. It is not recorded into a
  macro. Anything else is refused with an error naming the command. A command added after M8
  is off until it is classified here and passes `menu_commands_stay_inside_the_document`. Of
  waves A, B and C1, only Insert Date Time (customized) is on. Comment/Uncomment's five edit in
  memory but stay off until that test's documents have comment symbols (on plain text they do
  nothing, so the test would prove nothing); the others write files, reach out, change
  settings or view state, or act on app-wide state (macros, the Shortcut Mapper).

There is no call that writes a file: a plugin changes a document, which reaches disk through
`safe_save` when the user saves, or at quit as a new file when it is untitled (MAC-QUIT-1). Tests:
`host_calls_are_answered_and_unknown_ones_refused`,
`opening_and_reading_a_file_needs_the_user`, `plugins_run_only_in_memory_commands`,
`a_plugin_inserts_the_customized_date`,
`the_plugin_command_list_is_in_memory_only`, `a_recreated_slot_is_a_new_run`,
`another_plugin_cannot_read_a_document_while_it_opens`, `menu_commands_stay_inside_the_document`,
`allow_once_grants_a_document_another_run_owns`, `a_consent_answered_after_its_run_stopped_opens_nothing`,
`replacing_keeps_inserted_breaks_and_moves_old_exceptions`,
`lf_offset_inverts_the_view_and_refuses_inside_a_break`, the exit test.

## PLUG-MENU-1 — The Plugins menu

`PluginsManager::initMenu` (`PluginsManager.cpp:622-640`): each plugin's submenu, named by
`getName`, first; then, when there is a plugin, a separator, *Plugins Admin...*
(`IDM_SETTING_PLUGINADM`, `menuCmdID.h:616`) and a separator; then the menu's own items
(*Open Plugins Folder...*). With no plugin, Notepad++'s fixed positions put *Plugins Admin...* and
its separator after the first item. An item's key is bound as Notepad++'s menu keys are mapped
(CMD-MAC-1, `PluginsManager.cpp:596-603`), unless another command has that key, and only with
Cmd, Ctrl or Alt: a bare or Shift-only key is ignored. The key the user set in the Shortcut
Mapper's Plugin commands tab (shortcuts.xml's `PluginCommand`, SHORT-PLUGIN-1) replaces the
plugin's own, and a cleared one leaves the item without a key. A plugin's keys are unbound when it
stops or is disabled. Tessera adds its AI submenu last. Tests: the exit test,
`the_plugins_menu_without_plugins`, `plugin_keys_leave_with_the_plugin`.

## PLUG-CRASH-1 — Crash or timeout

When a running plugin exits or is killed, Tessera names it in a prompt with the reason, keeps its
submenu with every item disabled, and offers *Restart* (Notepad++ names the plugin in
`pluginCrashAlert`, `PluginsManager.cpp:662`, and keeps running it). Documents are untouched.
Test: the exit test (Hang killed mid-request, the editor still edits).

## PLUG-ADMIN-1 — Plugins Admin

Lists every installed folder with its state (Running, Enabled, Disabled, Stopped with the reason,
Not valid with the reason) and *Enable*/*Disable* and *Remove*. A folder's name is the one in the
plugins folder's listing, never one taken from an error. Remove asks, opens the plugins folder
once with no link anywhere in its path before anything is written, disables (the enable record goes
through the settings door, as every record write does) and moves the folder to the Trash from the same descriptor (`safe_save::trash_entry`): the Trash
is opened with no link anywhere in its path, the name must be in the folder's own listing and a
real folder, and one `renameatx_np(RENAME_EXCL)` moves it, so nothing in the Trash is replaced
(a taken name gets " 2", " 3"). Tests: `a_folder_is_named_by_the_listing`,
`remove_moves_only_the_listed_entry`, `trash_entry_moves_only_a_listed_folder`. Notepad++'s Available and Updates tabs download a
list from the network (`WinControls/PluginsAdmin/pluginsAdmin.cpp`); Tessera shows them disabled.
