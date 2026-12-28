# 12 — macOS integration

Rules in this chapter are **Tessera-only**: Notepad++ has no counterpart, so they cite no upstream
source. Each one names the practice it follows in BBEdit 16.1 (read from its installed bundle on
2026-11-09, never launched) and the fixture that proves it. None changes a Notepad++ format or a
behavior path Notepad++ defines, except the three under "Safety additions", which the owner
accepted as exceptions.

## Adopted

### MAC-LAUNCH-1 — Interrupted-launch guard (M2b)

BBEdit asks before reopening documents when the previous launch did not finish, and Shift at launch
skips reopening (`Localizable.strings`: `UNCLEAN_START_MAIN`, `STARTUP_BYPASS_MAIN`).

- Tessera creates `<settings>/launching` before it loads the session (VIEW-LAUNCH-1) and removes it
  when every buffer of the session has loaded.
- If that file exists at launch, or Shift is held, ask "Reopen Documents" (default) /
  "Don't Reopen Documents".
- "Don't Reopen Documents" makes the whole run behave as `-nosession`: no session load, no
  `session.xml` write at quit, no snapshot writes or deletions. It holds for the whole run: a
  later launch's `-nosession`, or its absence, sets the command-line flag (MAC-CLI-1) but does not
  lift this choice. `session.xml` and `backup/` stay
  byte-identical, so the next normal launch can still recover them.
- Fixture MAC-01: a marker left behind produces the question; after "Don't Reopen" and a quit,
  `session.xml` and every payload are unchanged.
- Tessera (`lifecycle::restore_at_launch`): the marker is written and removed through the
  settings door, and any entry at `launching` (a link or a folder too) counts as left behind.
  Shift is `+[NSEvent modifierFlags]` as the app starts. The question reads "Reopen the
  documents of the last session?". After "Don't Reopen Documents" the marker stays, so the next
  launch asks again. The marker is removed only when every document of the session loaded
  without an error; a session that would not parse, a `session.xml` or its backup that is there
  but cannot be read, a file that would not open, or a payload of `backup/` that would not read
  or decode keeps it, so the next launch asks too (`a_restore_error_keeps_the_launch_marker`,
  `an_unreadable_session_keeps_the_launch_marker`). Nothing in the run lifts the `-nosession` it set, a later `-nosession` or
  preference change included. A launch with `-nosession` loads no session and asks nothing.
  Tests: `mac_01_an_interrupted_launch_asks_and_dont_reopen_keeps_the_session`,
  `an_interrupted_launch_reopened_loads_and_clears_the_marker`,
  `shift_at_launch_asks_before_reopening`.

### MAC-FD-1 — Open-file limit

launchd starts an app with a soft limit of 256 open files (`launchctl limit maxfiles`). At
startup, after the `--printenv` branch and before any window or child process, Tessera raises
the soft limit as Zed's own `main` does (`util::increase_open_file_limit`, Zed v1.28.1
`crates/util/src/util.rs:239-268`, called at `crates/zed/src/main.rs:303`): to 10,240 on macOS,
never above the hard limit, never lowering a higher inherited one. A failure is logged and the
launch continues. Child processes (Run commands, pi, plugins) inherit the raised limit. No
Notepad++ counterpart: Windows has no such per-process default. Test:
`tests::startup_raises_the_open_file_limit` in `crates/tessera/src/main.rs`.

### MAC-LIFE-1 — The app owns what reopens (M1)

BBEdit sets `NSDisablePersistence` and keeps its own state files. Tessera does the same:
AppKit/SwiftUI window restoration is off (`restorationBehavior(.disabled)` on the scene), and
`session.xml` is the only record of what reopens (ADR 0007). Fixture MAC-02: after `kill -9`, no
window or tab appears that `session.xml` does not describe.

### MAC-DOC-1 — Document types without taking ownership (M1)

BBEdit declares text types as Editor with default rank and a final "Anything" entry with rank
Alternate. Tessera's `Info.plist.in` declares `public.data` as Editor with `LSHandlerRank`
Alternate, so "Open With" and drops on the Dock icon work for any file and installing Tessera
never changes a default handler. It claims no Notepad++ format as an owned type. Fixture MAC-03:
the built bundle's `CFBundleDocumentTypes` has no `Owner` rank. Notepad++'s Preferences > File
Association page (registry) has no macOS equivalent and stays out (windows-mapping).

### MAC-FIND-1 — Find pasteboard (M3a)

BBEdit shares its search string with other apps (`FindDialog_UsesFindScrap`) and has Use Selection
for Find.

- Every search that reads Find what (SRCH-FIND-1 step 1, Replace, Replace All, Count, Mark All)
  also writes that text to `NSPasteboard(name: .find)`.
- Tessera never reads the Find pasteboard on its own: what Find Next searches stays what
  Notepad++'s rules say (SRCH-FILL-1).
- Search > Use Selection for Find (⌘E) puts the selection in Find what with SRCH-FILL-1's rules,
  without showing the panel. It counts as "the dialog has been opened" for Find Next
  (`NppCommands.cpp:1604`), as Notepad++'s nearest command, Select and Find Next, also creates the
  dialog (`NppCommands.cpp:1636–1641`). The explicit command works with automatic dialog fill
  turned off. It respects the word-at-caret setting and the fill length threshold. A valid
  selection also becomes the Find pasteboard text. If a floating Find window is already open,
  subsequent actions in it target the workspace that supplied the selection. Without accepted
  text, the current query and workspace stay as they were.
- Fixture MAC-04: after Find Next for `abc`, the Find pasteboard holds `abc`; copying another
  string to it from outside does not change the next Find Next.
- The Find dialog and Search commands share the raw query through GPUI's separate Find
  pasteboard. Extended search keeps the user's escapes there and decodes them only while
  searching. [Apple's Find pasteboard](https://developer.apple.com/documentation/appkit/nspasteboard/name-swift.struct/find).

### MAC-CLI-1 — Command-line tool (M9, landed; ADR 0021)

CLI diagnostics and names escape terminal control characters. The `text` reply also escapes
them when stdout is a terminal and preserves the document text when stdout is redirected.

BBEdit ships a small tool separate from the app (`Contents/Helpers/bbedit_tool`, man page
`Resources/bbedit.1`) that hands files to the running app and can wait until they close. Tessera's
is `Contents/MacOS/tessera-cli` (crate `tessera_cli`), linked as `tessera` by the menu command
below, where the user picks.

- It reaches the running app over a Unix socket, `tessera-cli.sock` in the per-user temp folder
  (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, Apple `confstr(3)`). Its folder, also under
  `TESSERA_CLI_SOCKET`, is opened with `O_NOFOLLOW | O_DIRECTORY` and must be, by `fstat`, the
  user's and 0700; the socket is bound under umask 0177, so it is 0600 when it appears. Each end
  checks the other's uid with `getpeereid(3)` against its own. An entry at the path is replaced
  only when `fstatat` on the folder's descriptor shows a socket of the user that no app answers,
  and it is removed with `unlinkat` on that descriptor; anything else is refused and named. Replies leave the UI thread, at most 8 at
  once (the next client is dropped unanswered), and a client that reads nothing for 5 s is dropped.
- Commands: `open <files>`, `list`, `goto <line> [col]`, `run <IDM_* name or id>`, `text <file>`,
  `wait <files>`. Bare files mean `open`. `list` escapes control and format characters so terminal
  output cannot be spoofed by filenames. `text` reads an open document's buffer, its breaks as
  their own bytes, never the disk, and refuses a file that is not open; a name that is no file on
  disk reaches the untitled tab of that name (`tessera text "new 2"`), and a real file of that name
  wins (`text_reaches_an_untitled_document_by_its_name`). `run` goes through the
  menu's funnel (CMD-FUNNEL-1) and performs only editor commands: those the lists next to each
  handler mark as touching no disk, clipboard or directory listing, starting no other program,
  opening no URL and reaching no network (`menus::reach` is `Reach::Editor`; ADR 0021).
  It refuses, naming the command, one the menu shows disabled and every other one (Save and its
  variants, Reload, Move to Trash, Open, Open file under caret, every cut, copy and paste, path
  completion, the digests, Debug Info, Summary, Encode in and the character sets, Search on
  Internet, View Current File in, Open Containing Folder, Open in Default Viewer, the ? menu links,
  printing, macro playback). A command `run` performs acts on the front window's active
  document, as the menu does in a key window, also when no Tessera window is key (a locked
  screen, the app in the background): that document's editor takes the focus and the window
  draws a frame first, since macOS draws none for a window it does not show, and a Zed action
  would otherwise reach only the window's root (where New opens a window of its own). One that
  document's editor does not take is refused, naming it, so the tool exits non-zero rather than
  report a command that did nothing (`run_reaches_the_front_document_of_a_window_that_is_not_key`). `wait` replies once
  every file it opened has no tab, so `EDITOR="tessera wait"` works (fixture MAC-05).
- Notepad++'s own flags where they map, with their meaning: `-nLINE`, `-cCOL`
  (`winmain.cpp:759–760`; applied as `Notepad_plus.cpp:7162–7187` does: past the last line goes to
  the last line, and the column counts a tab to its stop, `SCI_FINDCOLUMN`, at Notepad++'s default
  tab size 4), `-lLANG` (`winmain.cpp:267–273`; the Language menu command `IDM_LANG_<LANG>` when
  Tessera performs it), `-ro` (`winmain.cpp:342, 730`; Edit › Read-Only on the files opened),
  `-multiInst` (`winmain.cpp:340, 722`; Tessera is one process, so a new window), `-nosession`
  (`winmain.cpp:345, 733`): when the CLI starts the app, it starts it with `-nosession`
  (`open -g -a <bundle> --args -nosession`, or the binary with the flag), and that run neither
  loads the last session nor writes `session.xml` at quit nor takes snapshots
  (`Notepad_plus_Window.cpp:93, 185`; `NppBigSwitch.cpp:997, 3040`; `Parameters.h:871`). With
  the app already running, an open request that hands it files carries the flag, and the app
  takes it as its own, as Notepad++ assigns a later launch's `_isNoSession` to
  `_isCmdlineNosessionActivated` (`COPYDATA_PARAMS`, `NppBigSwitch.cpp:941`, sent only with
  files, `winmain.cpp:902-919`): after a later `-nosession` the running app writes no session at
  quit and takes no snapshots, and a later plain open turns both back on
  (`lifecycle::set_no_session`; tests `nosession_is_a_launch_option`,
  `a_nosession_launch_starts_the_app_with_nosession`,
  `a_later_launch_sets_nosession_in_the_running_app`). The value is attached as in
  Notepad++ (`getParamVal`, `winmain.cpp:229–243`); `-n 12` apart is also taken. `--` ends switches,
  and an unknown flag is ignored, as Notepad++ ignores it.
- With no app answering, the tool starts the bundle it sits in (`open -g -a`) or the `tessera`
  binary beside it with the whole command line, files included (CLI-TOOL-1, `Launch::args`), as
  a first Notepad++ reads its own, and waits up to 60 s for the socket; it then sends `launched`
  in place of the open, answered once the launch has opened its files (and, for `wait`, once
  they are closed), so the started app's own launch opens them and nothing races it.
- `tessera -` (alone; anything after it is refused) reads standard input, at most 8 MiB: one
  byte more is refused, naming the limit, and nothing opens. The bytes become a new untitled
  document of the front window, or of a new one, decoded as a file's bytes are (`doc::load` with
  the documents' load options, ENC-LOAD-3: BOM, uchardet unless `DetectEncoding` is off, the
  UTF-8 check, the default code page; the first break's ending is the EOL mode and the others are
  kept), and unsaved, as a snapshot's draft is put back (`Documents::restore_draft`). Bytes no
  file could load as text (invalid UTF-8 after a BOM, malformed UTF-16) are refused before any
  document opens. Empty input opens an empty, clean new document. A `-` among files, or after
  `open`, is still a file named `-`. The bytes travel as hex in the one request line, whose
  bound is twice the limit plus 1 MiB (fixture MAC-06, tests `a_lone_dash_reads_standard_input`,
  `standard_input_past_the_cap_is_refused`, `standard_input_at_the_cap_reaches_the_app`,
  `standard_input_opens_as_an_unsaved_untitled_document`).
- Tessera › Install Command Line Tool… (`crates/tessera/src/install_cli.rs`), as BBEdit's
  application menu has "Install Command Line Tools…" (`en.lproj/BBEditMenus.strings`; BBEdit
  also offers it at first run, which Tessera does not): a save panel suggests `tessera` in `~/.local/bin` or `~/bin` when
  there is one, else the home folder, and the link goes only where the user picks; Tessera never
  picks a system folder itself. It points at the `tessera-cli` beside the running executable,
  resolved through links, and refuses to install a symlink pointing into `/AppTranslocation/`.
  A link already there to that tool is left as it is. A file, or a
  link to one, is replaced without a second question: the save panel already asked whether to
  replace it. A link to nothing, which the panel does not see, is named ("a link to …") and
  asked about, "Cancel" first, then "Replace". Replacing swaps the entry itself, never what a
  link there points to, in one rename of a link made beside it, and a folder is refused, never
  replaced. The result, or the
  error, is said in a message. Tests: `install_cli::tests`.
- The man page, `crates/tessera_cli/tessera.1` in mdoc, documents every command and flag of the
  usage; `build.sh` ships it as `Contents/Resources/tessera.1`, as BBEdit ships
  `Resources/bbedit.1` (`man <bundle>/Contents/Resources/tessera.1`). Test
  `the_man_page_covers_the_usage_and_lints_clean` (every usage command and flag, and
  `mandoc -T lint -W warning`).
- Tests: `crates/tessera_cli` (parsing, 0600 socket, stale socket, a file or link at the path and
  an open or linked folder refused, a folder swapped in after the check keeps its entry, a client
  that never reads, the reply-writer cap, refusals, start), and
  `cli_server::tests` (caret and read-only, `text` from the buffer, `wait` until the tab closes,
  `run` refusals, Search on Internet and Paste refused, every refused command `Reach::Outside`,
  every performed command classified), and `menus::tests::zed_reach_lists_match_the_actions`.

### MAC-AGENT-1 — AI agent mode (M9, landed; ADR 0021)

- Off by default; "Agent mode" in the AI panel toggles it per request. While on, the panel shows
  "can read and edit: <open documents>" and the request carries no document text: pi reads what it
  needs through tools.
- pi gets four tools from Tessera's extension (`crates/tessera/assets/pi/tessera-tools.js`):
  `tessera_list_open_documents`, `tessera_read_document` (64 KiB a call), `tessera_propose_edit`
  and `tessera_find` (literal text by decision, ADR 0021: a model-written regex would need a step
  budget; Find's own regex mode stays the user's). Built-ins are off by
  `--no-builtin-tools` and the `--tools` allowlist; `--no-mcp` and the other ADR 0012 flags stay.
- pi loads only Tessera's extension: `--no-extensions`, a cleared environment keeping only what pi
  needs (`PI_OFFLINE` and `PI_SKIP_VERSION_CHECK` kept, as they only reduce; every other `PI_*`,
  `NODE_OPTIONS`, `NODE_PATH`, `BUN_*`, `DYLD_*` dropped) and
  `PI_CODING_AGENT_DIR` at Tessera's `<data>/pi/agent` (ADR 0021). That folder's `auth.json` is a
  link to the user's pi login file, made at each agent start, so the user's logins work; nothing
  else from the user's pi folder is read. The folder is made 0700 even when it exists, and setup
  refuses, naming why, when the user's pi folder or login file is Tessera's own (same device and
  inode), so it never deletes the user's login. A provider that only an extension supplies
  (`pi-claude-auth`) is unavailable in agent mode, the accepted cost (ADR 0021).
- pi's stderr and non-JSON stdout are logged only as a byte count and a 24-character shape of
  character classes (`pi_rpc::redact`: letter `x`, digit `0`, whitespace `_`, other `.`).
- `agent::decide` answers each call and copies no other document's text: the panel's render and
  `tessera_list_open_documents` read titles only (`agent::open_documents`),
  `tessera_read_document` copies only the 64 KiB slice it returns, and `tessera_find` and
  `tessera_propose_edit` copy only the one document they name. Refused: every call with the
  mode off; a document named by a path or by an id no open document has; any tool Tessera did not
  define (a built-in that starts anyway stops the request).
- At most 64 pending proposals may be queued at once. Each proposal shows as old and new text
  with Apply and Reject; proposals longer than 512 characters on either side require expanding
  a scrollable full diff before Apply is offered. Proposal diffs and the chat answer both encode
  every character matching the editor's `is_invisible` predicate (controls, format characters,
  blank fillers, invisible marks and non-ASCII spaces) as `<U+XXXX>`, while Apply, Replace and
  Copy keep the text byte-exact. Apply is one undo step through
  `Documents::apply_view_edits` on the snapshot the proposal was made on, so a document changed
  since, or an edit whose range is not the proposed text, is refused.
- Quick Look `.session` previews cap input at 64 MiB and 10,000 `<File>` entries; session
  snapshot payloads are capped at 256 MiB, and `config.xml`/`shortcuts.xml` are written 0600.
- Tests: `agent::tests` (the negative control, over the window's buffers),
  `ai_panel::tests` (`proposal_snippets_flag_fillers_invisible_marks_and_non_ascii_spaces`,
  `chat_answer_encodes_hidden_characters_and_replaces_byte_exact`), `pi_rpc` (agent flags, tool calls answered, the
  environment kept, an aliased login refused and kept, an existing agent folder made 0700), `pi_rpc/tests/isolation.rs` (the real pi, started by `Client::spawn`, does not
  load an extension in the inherited agent folder that registers `tessera_read_document`, a plain
  pi with the same environment does, and a login in that folder's `auth.json` is pi's), `pi_rpc/tests/logs.rs` (no document text in the log).

### MAC-OPEN-1 — Encoding in the Open and Save panels (M7)

BBEdit's Open panel has "Read as:" and its Save panel has encoding and line-break pickers
(`OpenPanelAdditions.nib`, `TextSavePanelAdditions.nib`). In Tessera they only pre-apply menu
commands that already exist:

- Open panel: "Encoding: Automatic" plus the ENC-MENU-1 list. A specific choice loads the file as
  *Encoding > Character sets* would (that code page, detection off).
- Save As panel: shows the buffer's encoding and EOL; changing them equals *Convert to …* and
  *EOL Conversion* before the write.
- Fixture MAC-07: bytes written and buffer state equal those of the menu path.
- The Open selection is scoped to the new tab's bound read. An existing open tab keeps its
  current text and encoding. Save As carries the original tab through the native panel and
  preserves mixed endings when the line-ending choice stays on the current value
  ([file format panels](../specs/native-file-formats/spec.md)).

### MAC-SVC-1 — Services (M9)

BBEdit registers Services for selected text and file paths (`NSServices`, six entries). Tessera
registers "New Tessera Document with Selection" (text opens as an untitled buffer) and "Open File
in Tessera" (paths go through VIEW-OPEN-1). Fixture MAC-08.

- "New Tessera Document with Selection". `Info.plist.in`
  declares it (`NSMessage` `newDocumentWithSelection`, send type `public.utf8-plain-text`, no
  required context); `crates/tessera/src/services.rs` is the provider, and the text opens as
  `tessera -` opens standard input (`cli_server::untitled`), with the app brought forward. A
  pasteboard with no text is refused with a message to the caller. Test
  `services::tests::the_service_hands_the_pasteboards_text_on` (the declared message, the text
  handed on unchanged, no text refused).
- "Open File in Tessera". The bundle declares `openFiles` with `NSSendFileTypes` set to
  `public.data`. AppKit supplies the selected files as URLs. The provider accepts local file
  URLs in selection order and queues them through the normal Finder open path. If there are
  no local file URLs, the caller gets an error. Both Services menu entries appear when
  Launch Services registers the installed app. [Apple Services properties](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/SysServices/Articles/properties.html).

### MAC-PREF-1 — Settings Notepad++ does not have (M7)

BBEdit keeps factory defaults in data files with a declared type and range per key
(`*.defaults`, `ExpertPreferencesValueConstraints.json`) and lets the user search Settings
(`BBPreferencesSearchIndex.json`).

- A setting with no field in a Notepad++ file (for example the tool install path) lives in
  `UserDefaults`, declared once with key, type, default and range. It is never written to a
  Notepad++ file. Every setting Notepad++ has lives only in its Notepad++ file.
- The Preferences window filters pages as the user types in Search preferences. It searches
  the labels shown in the active language, including the Tessera page. The current page stays
  visible if it matches. Otherwise the first match is shown temporarily, and clearing the
  search restores the selected page. An unmatched query shows an empty result without changing
  settings. Notepad++ supplies the localized control labels (for example,
  `PowerEditor/installer/nativeLang/french.xml:1395` at v8.9.9).
- Fixture MAC-09: `config.xml` written with every Tessera-only setting changed is identical to one
  written with defaults.

### MAC-INT-1 — Shortcuts actions (M9)

BBEdit exposes a few text-in/text-out actions (`Metadata.appintents`: Sort Lines, Replace All in
Text, get and set front document text), not its whole command set. Tessera's intents do the same
and call the same NppCore extract as the menu command (ADR 0008, sorters). Fixture MAC-10: output
equals the menu command's for the same input and options.

Sort Lines and Replace All in Text run in the sandboxed extension via a small Rust static
library. The signed extension's metadata lists both actions, and native Swift invocation was
checked with mixed line endings, UTF-16 sorting, Extended search and Boost replacement.
See [Shortcuts text actions](../specs/shortcuts-text-actions/spec.md).

Get Front Document Text and Set Front Document Text are available to Shortcuts on macOS 13
or later. They require local authentication and use Tessera's active document in the app
process. Set is an undoable edit and leaves saving to the user. The Swift object links into
the main program while preserving the app's macOS 12 deployment target. Verify Shortcuts
registration and invocation on the installed bundle
([front-document intents](../specs/front-document-intents/spec.md)).

### MAC-INT-2 — App Intents "Open in Tessera" and "New Tessera document with text" (M9)

Built on 2026-11-21 (macOS wave), after the 2026-11-19 deferral; the owner's release step
proves it in Shortcuts.

- `Contents/Extensions/TesseraIntents.appex`, an ExtensionKit App Intents extension
  (`AppIntentsExtension`, extension point `com.apple.appintents-extension`; Apple, "App
  Intents"), sandboxed, from `apple/Intents/`. "Open in Tessera" takes files and hands them to
  the app holding the extension through Launch Services (`NSWorkspace.open(_:withApplicationAt:)`),
  as Finder's Open With does (VIEW-OPEN-1). "New Tessera document with text" takes text and
  performs MAC-SVC-1's "New Tessera Document with Selection" (`NSPerformService` on a private
  pasteboard), so it opens as an untitled document. Neither reaches the network or writes a file.
- Build (`tools/build_apple.sh`, from `build.sh`), with no Xcode project: `swiftc -wmo
  -emit-const-values-path` with `-Xfrontend -const-gather-protocols-file`, then Xcode's
  `appintentsmetadataprocessor` with the options its `--help` lists (not an Apple document)
  writes `Contents/Resources/Metadata.appintents`, whose `extract.actionsdata` names these
  two intents alongside MAC-INT-1's text actions.
- Proved without registering anything: `tools/check_bundle.py`, run by `build.sh` on each
  bundle (the extension point, the sandbox entitlement, `codesign --verify --deep --strict`,
  the metadata naming the extension's four intents with their titles), and `tools/apple_tests.sh`
  (`containingApp`, the service name against `Info.plist.in`). Not proved here: Shortcuts
  listing and running them, which needs Launch Services to register the installed app; the
  owner checks it after the release step's `./build.sh --install`. Tessera and its tests run
  neither `lsregister` nor `pluginkit` (ADR 0011).

### MAC-QL-1 — Quick Look previews of Notepad++'s own files (M9)

Session preview decodes SAX2 attribute references in a single pass with entity substitution off.

Built on 2026-11-21 (macOS wave), after the 2026-11-19 deferral; the owner's release step
proves it with `qlmanage -p`.

- `Contents/PlugIns/TesseraPreview.appex`, a view-based preview extension
  (`com.apple.quicklook.preview`, `QLPreviewingController`; Apple, "Quick Look"), sandboxed,
  from `apple/QuickLook/`, built with `swiftc -application-extension` linked at
  `_NSExtensionMain`.
- What it previews: a saved session. `shortcuts.xml` and `*.udl.xml` are `public.xml`, which
  macOS already previews as text; claiming `public.xml` would replace the preview of every XML
  file, so the extension claims none. A saved session (File › Save Session…) takes the
  extension `config.xml`'s `sessionExt` names, empty by default (`NppIO.cpp:2859-2866`,
  `Parameters.cpp:6822-6823`); Tessera's `Info.plist.in` imports
  `com.mneves.tessera.npp-session` for `.session`, conforming to `public.xml` (imported, never
  exported or owned, MAC-DOC-1), and the extension claims that type alone. A session saved
  under another extension is not previewed.
- The preview reads what `getSessionFromXmlTree` reads (`Parameters.cpp:3416-3755`): each view
  that holds files, its files in tab order with the active one marked, the language, read-only
  and kept unsaved changes (`backupFilePath`). An entry without `filename` is skipped, as there.
  It opens no file the session names; XML that is no session fails the preview, and Quick Look
  falls back to its own.
- Proved without registering anything: `tools/apple_tests.sh` (`sessionPreviewText` and
  `readSession` on a session, an empty view, XML that is no session, bytes that are not XML, a
  stray `File`) and `tools/check_bundle.py` (the extension point, the one claimed type, the
  imported and not exported type, the sandbox entitlement, the signature). Not proved here:
  `qlmanage -p` on a session, which needs PlugInKit to know the extension through the installed
  app; the owner checks it after `./build.sh --install`.

### MAC-SPOT-1 — Spotlight (M9; privacy decision, ADR 0021)

- Opening a file donates nothing to Spotlight while the setting below is off: Tessera makes no
  Core Spotlight or `NSUserActivity` call then (`crates/tessera/src/spotlight.rs`).
- "Index recent files in Spotlight" (`UserDefaults` key `TesseraIndexRecentFilesInSpotlight`, off
  by default, MAC-PREF-1) is the one control of the Preferences dialog's Tessera page, after
  Notepad++'s pages; it is never written to a Notepad++ file. While it is on, each file opened in
  a window is indexed as one `CSSearchableItem` whose identifier and content URL are its path and
  whose title is its name; no byte of the file is read for it. Turning it off deletes every item
  Tessera indexed (`deleteAllSearchableItems`) and indexes nothing more.
- Tests run on an in-memory setting and a recorder in place of `NSUserDefaults` and Core
  Spotlight, so no test writes the user's defaults or the system index:
  `spotlight_gets_nothing_while_the_setting_is_off`.

### MAC-PLUG-1 — Loading third-party code (chapter 10, M8)

BBEdit carries `com.apple.security.cs.disable-library-validation` to load third-party language
modules under the hardened runtime. Tessera's plugin chapter must state the same entitlement, or
choose out-of-process plugins instead.

### MAC-REST-1 — Document text the app keeps at rest (hardening K8, SEC-16)

No BBEdit counterpart was read for this rule; it answers the security gate's SEC-16.

- The folder that holds document text, `<settings>/backup/` (snapshot payloads), is exactly 0700,
  and every file in it (payloads, their reservations, their temporary files while they hold the
  bytes) exactly 0600, whatever the umask and whatever mode an earlier run left the folder with.
- A document save stages its bytes in a 0700 directory as a 0600 file (ENC-EX-3), then publishes
  them with the replaced file's permissions, a kept deletion with its previous ones (VIEW-EXT-1),
  and a genuinely new document with `0666 & ~umask`, as any program creating a file.
- Everything else follows the umask: the settings folder, `session.xml`, its `.tmp.*` while it is
  written, `session.xml.inCaseOfCorruption.bak`, `session.xml.fail2Load` and the `launching`
  marker. They hold paths, positions and settings, not document text. The production settings
  folder is under `~/Library`, which macOS creates 0700.
- Permissions are access control, not encryption. Encryption at rest is the volume's (FileVault);
  the owner's SEC-16 record, [data-at-rest.md](../security/data-at-rest.md), accepts it for
  user-managed storage.

The files and folders the app creates, by `lstat` under umask 022 (2026-11-11, a temporary probe
over a test settings folder and document folder; the payload's `.tmp.*` mode read at its sync).
Rows marked "source" were read from the code, not measured:

| Created | Holds | Before K8 | Now |
|---|---|---|---|
| settings folder | the rest | 0755 | 0755 |
| `backup/` | payloads | 0755 | 0700 |
| `backup/<payload>` | document text | 0600 | 0600 |
| `backup/<payload>.tmp.<uuid>` | document text | 0644 | 0600 |
| Foundation's own intermediate file for `Data.write(.atomic)` (source) | document text | 0644 | none: no longer used |
| a payload published with no reservation | document text | 0644 | 0600 |
| `session.xml`, its `.bak` | paths, positions | 0644 | 0644 |
| `session.xml.tmp.<hex>` (source: `NppSession.cpp` creates it with the existing file's mode, else 0644 narrowed by the umask) | paths, positions | 0644 | 0644 |
| `session.xml.fail2Load` (source: a move, keeps the mode) | paths, positions | 0644 | 0644 |
| `launching` | nothing | 0644 | 0644 |
| `<folder>/.tessera-<uuid>/` | document text, during a save | 0700 | 0700 |
| `<folder>/.tessera-<uuid>/doc` | document text, during a save | 0600, or 0644 for a kept deletion | 0600 |
| a kept deletion of a 0600 document | document text | 0644 | 0600 |
| Save As onto no file, "Create it?" | document text | 0644 | 0644 |

Fixture: `SessionFileTests.snapshotTextIsPrivateAtRestWhateverTheFolderWasBefore` (a `backup/`
left 0755 comes back 0700; the temporary file at its sync, the payload and an unreserved payload
are 0600); `SessionFileTests.aBackupFolderRemovedMidSessionComesBackPrivate`;
`SaveBindingTests.aKeptDeletionComesBackWithItsPreviousMode` and `aKeptDeletionComesBackInItsGroup`.

## Window chrome (owner decision, 2026-11-10)

Notepad++ compatibility is about files and behavior, so the chrome takes the macOS form wherever
the effect is the same. These rules cite Notepad++ only where they keep one of its behaviors. The
exact metrics are in [docs/specs/ui-chrome/spec.md](../specs/ui-chrome/spec.md).

### MAC-CHROME-1 — Tab bar (M2a chrome)

- One tab bar per view, 30 pt high, tinted against the window background. The active tab takes
  the editor's background colour and has no line under it, so it joins the editor.
- Keyboard focus is marked on the tab bar and nowhere else: the focused view's active tab carries
  a 2 pt accent-coloured line along its top edge and a medium-weight title.
- A tab is 96 to 220 pt wide; a longer name is truncated in the middle. Its trailing slot shows
  the close button under the pointer and on the active tab, a dot while the buffer has unsaved
  changes, and nothing otherwise. A read-only buffer shows a lock before its name.
- Selecting a tab scrolls it into view.
- A "+" button creates a document in that view and gives it the focus; so does a double-click on
  the empty part of the bar, as Notepad++'s tab bar sends `IDM_FILE_NEW`
  (`WinControls/TabBar/TabBar.cpp:1215–1243`). The "+" follows the last tab while the tabs fit
  and stays at the bar's trailing edge when they overflow.
- A dragged tab travels as the app's own pasteboard type (`com.mneves.tessera.tab`, exported in
  `Info.plist.in`). Tab drop targets accept nothing else, so text dragged from the editor or from
  another app always reaches Scintilla. While a tab is over a bar, a 2 pt accent line marks where
  it will land; move and clone follow VIEW-MOVE-1.
- To VoiceOver a tab is one element: its name, then "edited" and "read-only" when they apply,
  selected when active, with a "Close" action.
- Inactive titles and glyphs keep at least 4.5:1 contrast against the bar in both appearances.
- Tests: `TabBarTests` (slot rule, labels, insertion line against `ViewTabs.move`, new document
  in a view, pasteboard type) and `SnapshotTests` (`six-tabs`, `overflow`, `long-name`,
  `two-views`). Not proved: a live drag in the running app.

### MAC-CHROME-2 — Window (M2a chrome)

- The workspace window exists after every launch, whether or not macOS activates the app, and a
  launch that is not activated does not take the focus. Fixture MAC-04: `open -g -n` on the
  installed app yields one workspace window within 10 s, with and without a file argument.
- Title. Notepad++ shows `*<path or name> - Notepad++` (`Notepad_plus::setTitle`,
  `Notepad_plus.cpp:4360–4390`). Tessera shows the same facts in the macOS form: the title is the
  active buffer's name alone; a file on disk is the window's represented file, which gives the
  proxy icon and the path menu; unsaved changes set the window's edited state (the dot in the
  close button) instead of the asterisk. An untitled buffer has no represented file. A launch
  with files changes the active buffer before the window exists; the window shows the latest
  state when it attaches (`WindowStateTests.stateChangedBeforeTheWindowAttachesIsShownOnAttach`).
- The two views share the window through a divider the user can drag; each keeps at least 240 pt.
  A hidden view takes no space.
- Menus: one View menu holds the app's view commands above Enter Full Screen. Shortcuts follow
  Notepad++'s defaults (`Parameters.cpp:115–122`) through the Ctrl→⌘ rule of
  [windows-mapping.md](windows-mapping.md); Save As keeps ⇧⌘S, which macOS reserves for it, so
  Save All takes ⌥⌘S.
- View › Always on Top (`NppCommands.cpp:2412-2418`) flips its check mark and keeps that window
  above the others: `NSFloatingWindowLevel`, or `NSNormalWindowLevel` when turned off, set on the
  NSWindow behind GPUI's view. The check follows the active window. Test
  `always_on_top_toggles_its_check_mark` (the check; GPUI's test platform has no NSWindow, so the
  level is not observed by a test).
- View › Post-It (`NppCommands.cpp:2484-2489`, `postItToggle`, `Notepad_plus.cpp:6298-6409`)
  hides the status bar and the window's tab bars and keeps the window on top; leaving it gives
  them back and turns Always on Top off only if it was off before (6308). Departures: the title
  bar stays (Notepad++ sets `WS_POPUP`); the menu bar stays, because AppKit hides it outside full
  screen only with the Dock too (`NSApplicationPresentationAutoHideMenuBar` needs
  `AutoHideDock` or `HideDock`, Apple's Kiosk Mode tech note, "Valid Combinations of
  Settings"), so Notepad++'s restore button is not needed: the menu item or F12 leaves. Zed's
  status bar is one setting for the app, so it stays hidden while any window is in Post-It. Test
  `post_it_hides_the_chrome_and_gives_it_back` (the tab bar through the rule every pane gets,
  `commands::view::shows_tab_bar`). A window that closes drops its Post-It, Distraction Free and
  Always on Top state, so the other windows get their status bar back (test
  `closing_a_post_it_window_gives_the_others_their_status_bar`).
- View › Distraction Free (`NppCommands.cpp:2491-2496`, `distractionFreeToggle`,
  `Notepad_plus.cpp:6412-6484`) is full screen, Post-It, the active view alone and padding on both
  sides: Tessera zooms the active pane, which hides the other panes and the docks as Notepad++
  hides its other view and docked panels, and turns on Zed's centered layout for the padding
  (its width is Zed's, not `getDistractionFreePadding`). macOS full screen hides the menu bar. It
  starts only when neither full screen nor Post-It is on, and while it is on Full Screen and
  Post-It do nothing (2477-2489). Departure: Notepad++ leaves only while all three are still on;
  a macOS window can leave full screen by its own button, so the command always leaves
  Distraction Free and leaves full screen only if still in it. Test
  `distraction_free_combines_full_screen_and_post_it`.
- **VIEW-HIDE-1.** View › Hide Lines (`NppCommands.cpp:2758-2762`, `hideLines`,
  `ScintillaEditView.cpp:4126-4209`) hides the lines from the selection's start to its end, never
  the document's first or last line, and nothing in a document of fewer than three lines; a new
  section touching or overlapping another becomes one with it (4170-4202). Tessera folds each
  section's text alone, from its first line's start to its last line's end, behind a placeholder
  of its own (`commands/hide_lines.rs`), so the breaks around it stay outside the fold and Delete
  or Backspace beside it removes one character, as Scintilla's hidden lines do (`Editor.cxx:2418`;
  Zed deletes a fold as a unit, `Z/editor/src/editor.rs:5325`). The section's anchors follow edits
  inside it and beside it. Unfold All and Zed's fold toggles leave a section hidden, as Notepad++
  hides marked lines again after Unfold All (2702); a click on the placeholder reveals that
  section, as the margin arrows do (4211). A view command: `tessera-cli run` performs it, plugins
  may not. Tests `hidden_lines_stay_hidden_until_revealed`,
  `an_edit_beside_hidden_lines_removes_one_character`, `a_section_of_empty_lines_is_hidden`.
  Empty lines hide as any others: `hideLines` marks the lines around the selection whatever they
  hold (4173-4206). Departures: a section shows as one line holding "⋯", where Scintilla removes
  the lines and marks the lines around them in the margin; a section of one empty line has no
  text for Zed to fold, so Tessera folds the line break before it and the "⋯" ends the line above;
  sections last the session and are not written to `session.xml`.

### MAC-CHROME-3 — Status bar (M2a chrome)

- Notepad++'s status bar facts (`Notepad_plus::updateStatusBar`, `Notepad_plus.cpp:3258–3329`,
  `4592–4700`) in one 24 pt bar, leading to trailing: language; `Ln`, `Col` and, with a
  selection, `Sel characters | lines`; `Pos`; `Length` and `Lines`; end-of-line format; encoding;
  `Read-Only` when it applies. Numbers keep thousands separators in the system locale.
- The end-of-line and encoding fields are menus. Their items are the Edit > EOL Conversion formats
  and the Encoding menu's enabled *Encode in* and *Convert to* entries, built from the same lists
  and calling the same commands as the menu bar, under the same prompt gate. Notepad++ opens the
  same two menus from those status bar fields on a double-click or a right-click
  (`NppNotification.cpp:982–1065`).
- A narrow window drops fields by measured fit, least needed first: `Length`/`Lines`, `Pos`, the
  language, `Sel`, then the words `Read-Only`, leaving its lock. Two short forms follow (A4,
  [a4-extreme-values.md](../specs/ui-chrome/a4-extreme-values.md)): the end-of-line field shows `CR LF`, `LF` or `CR`
  instead of `Windows (CR LF)`, `Unix (LF)` or `Macintosh (CR)`, and last the caret drops its words
  (`1,000,001 : 1,000,001`). The end-of-line menu's items keep their full names. Line and column,
  end-of-line format, encoding and the read-only mark always show.
- Nothing is clipped up to the bound. The window's content is at least 400 pt wide. At 400 pt the
  last set fits whole, read-only, with CR LF and the widest encoding name in `EncodingCatalog`
  (`OEM 860 : Portuguese`), for 9-digit line and column in every locale (widest measured: my_MM,
  393 pt) and for 10-digit ones with Western digits grouped in threes (en_US, pt_BR, de_CH: 397 pt;
  fr_FR: 387 pt). A line or column is at most the document's length, so 10 digits need a document
  of at least ~1 GB. Past the bound (10 digits in Indian grouping, 404 pt, or Burmese digits,
  416 pt; 11 digits anywhere) the last set stays and the encoding, then the end-of-line menu,
  truncate; the caret never does.
- To VoiceOver each field is its own element with a full label ("Line 12, column 8",
  "End of line: Windows (CR LF)") in every set, short forms included.
- Tests: `StatusBarTests` (formatting, width rule, labels, the round-4 values and the 10-digit
  target rendered whole at 400 pt, the 9-digit bound measured in seven locales and the 10-digit one
  in three, the full labels in the short sets, truncation past the target,
  the menus' items against the menu-bar commands, refusal while the gate is held) and the
  `status-*` snapshots. Not proved: the menus'
  pop-up role as VoiceOver announces it.

### MAC-CHROME-4 — Editor surround (M4a, ui-chrome slice 2d)

- Colours around the text come from the appearance's styles file (STYLE-APPEAR-1); the active
  tab's fill is its Default Style background (STYLE-TAB-1).
- The line-number margin is Notepad++'s dynamic width
  (`ScintillaEditView::updateLineNumberWidth`, `ScintillaEditView.cpp:3581–3611`), re-run after
  every paint as Notepad++ does on `SCN_PAINTED` (`NppNotification.cpp:566–589`).
- Text starts 6 px from the margins (`SCI_SETMARGINLEFT`). This is a macOS adaptation: Notepad++'s
  default left padding is 0.
- Tests: `LanguageAdoptionTests` (`theMarginFollowsTheLastVisibleLine`,
  `theTextInsetSurvivesALanguage`, `anAppearanceChangeReappliesEveryView`) and the
  `cpp-5-lines`/`cpp-12000-lines` snapshots.

## Safety additions (owner decision, 2026-11-09)

These add a prompt or a copy that Notepad++ does not have. The owner accepted them as exceptions
to parity. Each is governed by a Tessera-only setting (MAC-PREF-1); with the setting off, behavior
is exactly Notepad++'s. They are recorded as exceptions in the chapters they touch.

### MAC-SAVE-1 — Warn before a save that loses characters

BBEdit warns when text cannot be represented in the target encoding and offers UTF-8 or cancel
("Unmappable character(s) detected"). Notepad++ saves silently (ENC-SAVE-1).

- Setting `warnOnLossySave`, default on. Before a save to a code page (ENC-SAVE-1), Tessera checks
  whether converting the document to that code page and back gives the same text.
- If not, it asks, naming the encoding, the number of affected characters and the first one with
  its line: "Save Anyway" / "Save as UTF-8" / "Cancel" (default).
- "Save Anyway" writes exactly the bytes ENC-CP-1 defines. "Save as UTF-8" runs *Convert to UTF-8*
  and then saves. "Cancel" leaves the file untouched and the buffer dirty.
- Snapshot payloads (VIEW-SNAP-1) and session writes never ask.
- Fixture MAC-11: U+0100 in a 932 buffer asks; "Save Anyway" writes `?`; with the setting off no
  question appears and the bytes are the same.
- Save, Save All, Save As, Save a Copy As, the close question's Yes, the Window dialog and
  macro saves use the same warning. Return selects Cancel. The answer applies to the
  original document and its specific revision. Save a Copy As performs any chosen conversion
  on the copy's bytes. A successful Save As publishes the approved document once. Tests:
  `lossy_save_warns`, `save_as_lossy_choice_stays_with_its_revision`.

### MAC-SAVE-2 — Ask before saving over a file that changed on disk

BBEdit warns at save time when the file "may have been changed on disk by another application".
Notepad++ overwrites when its detection is off or the reload question was answered No
(VIEW-EXT-1).

- Setting `confirmOverwriteChangedFile`, default on. At Save, if the file's last-write time differs
  from the one the buffer stored at load, reload or its last save, ask "Overwrite" / "Cancel"
  (default), naming the file. Tessera's preference governs this question for its documents.
- "Overwrite" proceeds with ENC-EX-3's save. "Cancel" leaves the file and the buffer as they are.
- Save As to another path uses the destination accepted in the panel. Keep at the deletion
  question records the missing entry in its original folder, so a later Save can recreate it.
- Fixture MAC-12: answer No to the reload question, then Save → the question; Cancel leaves the
  on-disk bytes intact.
- Identity clause (hardening K1, K7 and K7.1, implemented ahead of the rest of this rule): when the
  name now holds a different file — another device or inode than the one whose bytes the buffer
  read or last wrote, or than its folder, no file where one was recorded, or a file where a
  deletion was recorded — Save never
  writes, whatever the setting, and asks VIEW-EXT-1's question for that buffer instead of
  "Overwrite" / "Cancel". The writer enforces it through the folder's descriptor up to and through
  the swap, so a symbolic link swapped in after the file was opened, an atomic replacement by
  another program, and a racer acting during the save are all refused. Save As and Save a Copy As
  enforce the destination and its folder as the panel approved them, refuse a destination that
  cannot be looked up, and report a failure instead of asking. The
  rule and the ENOTSUP fallback's limit are in [03-editing.md](03-editing.md) under VIEW-EXT-1.
- The writer keeps the last-write time from the bound read, reload or successful write. Keep
  at the reload question leaves it in place. Overwrite approves the last-write time that
  triggered the question. The file's descriptor is checked again when publishing
  (`saving_after_keep_needs_approval_for_the_current_disk_revision`).

### MAC-RESCUE-1 — Keep discarded untitled text for a while (M7)

BBEdit keeps the contents of an untitled document closed with "Don't Save" for 7 days
(`RescueDiscardedUntitledDocuments`, `RescuedDocumentsCleanupInterval`). Notepad++ discards it.

- Settings `rescueDiscardedUntitled` (default on) and `rescuedDocumentsDays` (default 7, 1–365).
- When the user answers No for a non-empty untitled buffer, its text is written to
  `<settings>/rescued/` before the close completes. That folder is outside `backup/` and is never
  named in `session.xml`, so Notepad++ never sees it. VIEW-CLOSE-1's payload deletion is unchanged.
- At launch, files older than the limit are deleted. File > Rescued Documents lists the rest;
  opening one creates a dirty untitled buffer and removes the file when that buffer is saved or
  discarded.
- Fixture MAC-13: after the close, `session.xml` has no entry for the buffer and the rescued file
  holds its text; a file dated 8 days back is gone after launch.
- Rescue files use the bound private settings door. The Close All test covers keeping the
  tabs through Cancel and capturing both documents after No to all. Rescued tabs are
  associated with their original payload until successful Save or deliberate discard
  ([discarded untitled spec](../specs/discarded-untitled/spec.md)).

### MAC-QUIT-1 — Save untitled documents at quit

Notepad++ asks about each unsaved document at quit; a No loses an untitled one. Tessera saves the
untitled ones first, so quit does not ask about them and they reopen as files (owner request,
2026-12-27).

- Setting `saveUntitledAtQuit` (default on). It applies to Quit, and to closing the last window,
  which is Quit. Closing a tab, Close All and closing one window of several ask as before.
- Each untitled document with unsaved text becomes a new file in the default folder: Preferences ›
  Default Directory's own folder while that option is chosen and the folder exists (`openSaveDir` 2,
  FILE-DIR-1), else `~/Documents/Tessera`, made when missing. Tessera's settings folder and those in it
  are never used, not even as that fallback, since quit writes `session.xml` there; with neither folder
  usable, quit asks. A run with `TESSERA_DATA_DIR` uses that
  folder's `Documents`.
- The file is named after the tab, with `.txt` when the name has no extension (`new 1.txt`). A taken
  name gets the time, as Notepad++ names a backup (`new 1@2026-12-27_204100.txt`). The save goes
  through Save As's writer and checks and only creates: a volume without the exclusive rename, where
  it could replace another program's file, refuses it (`a_create_only_write_never_falls_back_to_a_plain_rename`).
- The session is collected after these saves, so it names the files, and the next launch opens them
  when *Remember current session* is on.
- A document that cannot be saved (the folder or volume refuses it, its file would not open as the
  same text, it is read-only) stays unsaved and is asked about (VIEW-QUIT-1). A
  file with a path of its own is always asked about: Tessera does not overwrite it unasked.
- Files saved before the user cancels the quit stay, and their tabs show them.
- In snapshot mode drafts are kept in `backup/` and nothing is saved here, unless quit cannot trust a
  payload and would ask.
- Tests: `quit_saves_untitled_documents_in_the_default_folder`,
  `quit_asks_about_an_untitled_document_it_cannot_save`,
  `a_plain_open_decides_whether_an_untitled_document_reads_back`,
  `quit_saves_untitled_documents_as_the_preferences_say`,
  `quit_never_saves_a_document_among_the_settings`,
  `quit_asks_about_an_untitled_document_that_would_not_read_back`.

## BBEdit-inspired power tools (0.5.0, `MAC-NAV-1` – `MAC-ERG-1`)

Shipped in 0.5.0 under `Tools › Tessera` (plus `Command Palette…` `⌥⌘P` and `Open File by Name…`
`⌘⇧O` in the `Tessera` application menu) and documented normatively in
[docs/specs/bbedit-features/spec.md](../specs/bbedit-features/spec.md): Command Palette, Open File
by Name, Open Counterpart, `tessera results`/`find`/`diff`, Unix Text Filters, expanded Shortcuts
App Intents (8 extension + 3 foreground document intents), Extract Matches / Process Lines
Containing / Find & Select All, Boost Pattern Playground, Zap Gremlins & Unicode/quote hygiene,
built-in Diff/Compare, persistent Highlight Patterns (`0600` via settings door), offline macOS
`NSSpellChecker`, regex-keyed Sort/Deduplicate, multiline CSV/TSV Columns, Canonize, Prefix/Suffix,
Hard Wrap, Copy/Cut & Append, Paste & Match Indentation, Copy as Styled HTML/RTF, Hex Dump,
bounded read-only `.gz`/`.bz2` viewing, auto-soft-wrap for long lines, and opt-in indent-only
`.editorconfig` support.

## Decided against (owner decision, 2026-11-09)

- Closing the window quits the app, as VIEW-WIN-1 says and Notepad++ does. BBEdit keeps running
  with no window; Tessera has one workspace window, so there would be nothing to show.
- External changes are detected on activation by timestamp (VIEW-EXT-1), as Notepad++ does, not by
  a continuous watcher as BBEdit does.

## Not adopted

- App Sandbox: BBEdit needs a read-write exception for `/` and a first-run access prompt.
- BBEdit's reload dialog labels: Notepad++'s question text is localized through `nativeLang.xml`.
- Multiple text windows, AppleScript dictionary, `x-bbedit://` URL scheme, per-save backup folders,
  FTP/Git/LSP, key emulations, its own updater: outside Notepad++'s feature set, or already defined
  by a Notepad++ setting.

## Not determinable from the bundle

BBEdit's key equivalents (menus are built at run time), its save mechanism, the CLI's exit codes
and wait protocol, what its large-file thresholds do, and VoiceOver behavior.
