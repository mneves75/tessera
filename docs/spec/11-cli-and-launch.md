# 11 — Command line and launch

Notepad++ reads its command line in `wWinMain` (`winmain.cpp:638`, the switches at `:716-790`):
each switch is a `FLAG_*` string (`winmain.cpp:340-362`) or a one-letter `-<c><value>` read by
`getParamVal` (`winmain.cpp:229-243`), and the result is a `CmdLineParams` (`Parameters.h:174-215`), which
`Notepad_plus::loadCommandlineParams` applies to the files it opens (`Notepad_plus.cpp:7098-7190`).
Tessera reads that command line in two places, the app and `tessera-cli`; launch behavior beyond
it is owned by 12-macos-integration.md (MAC-LAUNCH-1, MAC-CLI-1) and 03-editing.md (VIEW-INST-1,
VIEW-LAUNCH-1).

## The app's command line (CLI-APP-1)

`npp_core::command_line::parse`, read in `main.rs` before anything opens. An argument starting
with `-` is an option and never a file; every other argument is a file to open. An option Tessera
does not read, and a malformed number, are skipped.

| Flag | Notepad++ source | Tessera |
|---|---|---|
| files | `FileNameStringSplitter`, `Notepad_plus.cpp:7105` | opened in a new window, after which the session is restored (VIEW-LAUNCH-1) |
| `-multiInst` | `FLAG_MULTI_INSTANCE`, `winmain.cpp:340, 722` | read and not acted on: each process is its own instance; a new one is started with `open -n` (VIEW-INST-1) |
| `-nosession` | `FLAG_NOSESSION`, `winmain.cpp:345, 733`; `_isNoSession` | no session restored, none written at quit, no snapshots (`lifecycle::init`) |
| `-ro` | `FLAG_READONLY`, `winmain.cpp:342, 730`; `doOpen(pFn, recursive, readOnly)`, `Notepad_plus.cpp:7146`; `NppIO.cpp:477-479` | each named file opens read-only; Toggle Read-Only clears it. A file the restored session holds keeps its state: Notepad++ restores the session first (`Notepad_plus_Window.cpp:188, 326`), and `doOpen` returns a file found open before it sets read-only (`NppIO.cpp:317-328`, `:478-479`); Tessera opens the launch's files while it restores the session, so it leaves the documents of the session's files. Tests: `read_only_opens_the_launch_file_read_only`, `read_only_leaves_a_document_the_session_restored` |
| `-n<line>` | `getNumberFromParam('n')`, `winmain.cpp:284-294, 759`; applied at `Notepad_plus.cpp:7162-7187` | the caret of each file the command line names goes to the line, once that file has opened (`command_line::Each`) |
| `-c<column>` | `getNumberFromParam('c')`, `winmain.cpp:760`; `Notepad_plus.cpp:7175-7179` | the display column on that line, a tab counted to its stop, as `SCI_FINDCOLUMN` counts it |
| `-l<lang>` | `getLangTypeFromParam`, `winmain.cpp:267-273`; `Notepad_plus.cpp:7151-7158` | each named file's language, by its `langs.xml` name, under `-udl=`; an unknown name sets none (`getLangIDFromStr`, `Parameters.cpp:5765-5790`) |
| `-settingsDir=<path>` | `FLAG_SETTINGS_DIR`, `winmain.cpp:357, 769-778`; `Parameters.cpp:1405-1423` | the settings folder for the run: the first one given, enclosing quotes stripped, an empty one ignored; a path that is no folder gets the "Invalid directory" message and the default folder (01-architecture.md, Settings location) |
| a folder | `doOpen`, `NppIO.cpp:513-516, 527-531`; `getMatchedFileNames`, `Notepad_plus.cpp:1944-1995` | every file under it, sub-folders included, hidden folders (a `.` name or `UF_HIDDEN`) left out, in Find in Files' walk order (SRCH-FIF-1); more than 200 ask `NbFileToOpenImportantWarning` first and No opens none (`NppIO.cpp:533-549`) |
| a wildcard (`*`, `?`) | `NppIO.cpp:355-360, 517-526` | a path that names nothing and holds `*` or `?` opens the files of its folder whose name its last part matches (`PathMatchSpec`, ignoring case), with the same question; never VIEW-OPEN-1.2's "Create it?" (`NppIO.cpp:364`). An existing file of that name opens as a file. The shell expands an unquoted pattern first; a quoted one, or one `tessera-cli` sends, reaches Tessera whole |
| `-r` | `FLAG_RECURSIVE`, `winmain.cpp:352, 738` | a wildcard matches in sub-folders too |
| `-openFoldersAsWorkspace` | `FLAG_OPEN_FOLDERS_AS_WORKSPACE`, `winmain.cpp:356, 739`; `Notepad_plus.cpp:7133-7138`; `Notepad_plus_Window.cpp:330-336` | no argument opens as a tab; after the session and the panels, Folder as Workspace is launched from scratch with the folders named as roots (`launchFileBrowser(fns, "", true)`) |
| `-openSession` | `FLAG_OPENSESSIONFILE`, `winmain.cpp:351, 737`; `Notepad_plus.cpp:7107-7120` | with exactly one file argument, it loads as a session (as File › Load Session, its roots included), never as a tab; an invalid one is logged, as `loadSession` fails quietly there. With other counts the files open as usual |
| `-udl=<name>` | `FLAG_APPLY_UDL`, `winmain.cpp:359, 792-804`; `Notepad_plus.cpp:7151-7154` | the first one, enclosing quotes stripped; each named file takes that user-defined language |
| `-monitor` | `FLAG_MONITOR_FILES`, `winmain.cpp:361, 740`; `Notepad_plus.cpp:7190-7194` | each named file is monitored as View › Monitoring does (VIEW-MON-1), without its questions |
| `-monitoringMode` | `FLAG_MONITORING_MODE`, `winmain.cpp:362, 741`; `Notepad_plus_Window.cpp:177-178`; `NppIO.cpp:466-470` | every file opened in the run (command line, session, File › Open) is monitored; not an untitled document, nor one a snapshot loaded dirty |
| `-fullReadOnly` | `FLAG_FULL_READONLY`, `winmain.cpp:343, 731`; `Notepad_plus_Window.cpp:94`; `Buffer.cpp:118-119` | every document of the run starts read-only (files, untitled, session ones); Toggle Read-Only still clears it |
| `-fullReadOnlySavingForbidden` | `FLAG_FULL_READONLY_SAVING_FORBIDDEN`, `winmain.cpp:344, 732`; `Buffer.cpp:821-826, 1514-1520`; `Notepad_plus.cpp:2776-2782, 9560-9561`; `NppIO.cpp:714-720` | as `-fullReadOnly`, and nothing clears it: Toggle Read-Only and Set/Clear Read-Only Flag of All are greyed, and any other path back (the end of monitoring) is put back to read-only; every save, Save As and Save a Copy As is refused before a byte is written, with `FullReadOnlySavingForbidden`'s message |
| `-notepadStyleCmdline`, `-z` | `FLAG_NOTEPAD_COMPATIBILITY`, `winmain.cpp:355, 712-718`; `stripIgnoredParams`, `:386-400`; `parseCommandLine`, `:103-200`; `convertParamsToNotepadStyle`, `:203-214` | `-z` and the argument after it are dropped and the arguments after those are one file name, joined by single spaces, as Notepad++ keeps the rest of its command line whole for the Notepad replacement syntax (macOS hands the arguments over already split); with `-notepadStyleCmdline`, `/p` and `/P` read as `-quickPrint`. `asNotepad.xml` beside the program (`Parameters.cpp:1174-1178`) is not read: Tessera has no program folder of the user's |
| `-noPlugin` | `FLAG_NO_PLUGIN`, `winmain.cpp:341, 729`; `Notepad_plus_Window.cpp:90-91` | no plugin process starts in the run, enabled ones included (`plugins::start`) |
| `-pluginMessage=<text>` | `FLAG_PLUGIN_MESSAGE`, `winmain.cpp:360, 749-752`; `Notepad_plus_Window.cpp:113-120` | the first one, enclosing quotes stripped, reaches each plugin the launch starts as `NPPN_CMDLINEPLUGINMSG` (`Notepad_plus_msgs.h:1240`) before its `NPPN_READY`; a plugin started later in the run does not get it |
| `-notabbar` | `FLAG_NOTABBAR`, `winmain.cpp:346, 728`; `Notepad_plus_Window.cpp:165-173` | every tab bar hidden for the run; the Tab Bar preference is left as it is (`view::shows_tab_bar`) |
| `-alwaysOnTop` | `FLAG_ALWAYS_ON_TOP`, `winmain.cpp:350, 735`; `Notepad_plus_Window.cpp:181-182` | the first window runs View > Always on Top once it is up |
| `-x<left>`, `-y<top>` | `getNumberFromParam('x'/'y')`, `winmain.cpp:762-763`; `Notepad_plus_Window.cpp:129-132` | with both given, the first window's top left goes there, in points from the main screen's top left (Notepad++'s are pixels); one alone is ignored, as `MoveWindow` needs both; both beat AppPosition: the window opens there at AppPosition's size, never maximized, and quit writes that frame back (`:198-199`, `Notepad_plus.cpp:995-1003`; VIEW-POS-1) |
| `-p<pos>` | `getNumberFromParam('p')`, `winmain.cpp:761`; `Notepad_plus.cpp:7160-7169` | each named file's caret goes to that byte, counted in the document's own bytes (UTF-8's, or its code page's in an ANSI document, which Scintilla holds in that code page: CP1252's "é" is one byte), moved back then forward to a character's start as `SCI_POSITIONBEFORE`/`SCI_POSITIONAFTER` do, a CR LF one unit, past the end the end; it wins over `-n`/`-c` (`npp_core::command_line::caret_position`) |
| `-L<code>` | `getLocalizationPathFromParam`, `winmain.cpp:275-282, 744`; `Parameters.cpp:1635-1641` | the run's localization is the shipped file the code names (`getLocPathFromStr`'s table, `localization_file`), in place of `nativeLang.xml`, which is neither read nor written; an unknown code changes nothing |
| `-titleAdd=<text>` | `FLAG_TITLEBAR_ADD`, `winmain.cpp:358, 781-784`; `Notepad_plus.cpp:4387-4392` | ` - <text>` ends every window title in the run, the first one given, quotes stripped |
| `-loadingTime` | `FLAG_LOADINGTIME`, `winmain.cpp:348, 736`; `Notepad_plus_Window.cpp:419-429` | once the launch's files are open, a message titled "Tessera loading time (hh:mm:ss.ms)" lists initialization, plugins (zero: they start in their own processes, PLUG-RUN-1), session, command line and their total as `hh:mm:ss.mmm` (`npp_core::command_line::loading_time`) |
| `--help` | `FLAG_HELP`, `winmain.cpp:349, 727`; `Notepad_plus_Window.cpp:431-434` | ? > Command Line Arguments... opens once the window is up, after the loading time; its text is Notepad++'s `COMMAND_ARG_HELP` (`AboutDlg.cpp:706-750`) with "Tessera" and macOS example paths (`npp_core::about::COMMAND_LINE_HELP`) |
| `-export=functionList` | `FLAG_FUNCLSTEXPORT`, `winmain.cpp:353, 723, 823-830`; `Notepad_plus_Window.cpp:448-449`; `NppBigSwitch.cpp:788-797`; `functionListPanel.cpp:174-238` | implies `-multiInst -nosession`; once the files are open the active document's function list is written beside it as `<path>.result.json` (compact JSON, keys sorted: `leaves`, `nodes` of `{leaves, name}`, `root`; an empty list left out; names in UTF-8 where Notepad++ uses the ANSI code page) through safe_save, then File > Exit. A document with no file writes nothing. The run is hidden (`ShowWindow(_hSelf, SW_HIDE)`, `Notepad_plus_Window.cpp:191-195`): its window opens with GPUI's `show` off and is never activated, nor is the app (`window_options`, test `an_export_or_print_run_opens_its_window_hidden`). The Dock still shows the app while it runs, as macOS shows every regular app; a question the launch asks (a missing file's "Create it?") is a sheet of the hidden window |
| `-quickPrint` | `FLAG_PRINTANDQUIT`, `winmain.cpp:354, 724, 823-828`; `Notepad_plus_Window.cpp:451-452`; `NppBigSwitch.cpp:800-805` | implies `-multiInst -nosession`; once the files are open the active document is printed as File > Print Now prints it, with no dialog and no window sheet, so the job is spooled before File > Exit runs. Hidden as `-export=functionList` is: Print Now prints with no window (`NSPrintOperation` with no view to sheet on) |

A file a folder or wildcard matched takes none of `-ro`, `-udl=` or `-monitor`, as `doOpen`
opens those with its defaults (`NppIO.cpp:545-547`); the run's modes still hold for it.

`-systemtray` (`FLAG_SYSTRAY`, `winmain.cpp:347, 734`) is read and does nothing: Notepad++
starts hidden as a notification-area icon (`_isPreLaunch`, `Notepad_plus_Window.cpp:138, 196-208`)
whose close minimizes back to it (`NppBigSwitch.cpp:2929`). macOS has no tray, and Tessera keeps no
menu-bar extra (windows-mapping.md, tray icon; config.xml's `TrayIcon` has no effect either).

The launch flags act in `commands::launch_flags::after_launch`, once the first window is up and
the session is restored, in `Notepad_plus_Window::init`'s order: `-alwaysOnTop` (`-x`/`-y`
place the first window as it opens, `app_position::init`, test
`x_and_y_beat_app_position_and_quit_writes_them`); then, once every file the command line names
as a tab has finished loading, however long it takes (the first window opens them after it comes
up, VIEW-OPEN-1, and its open gives their documents in the order given), what
`loadCommandlineParams` applies to each of them
(`Notepad_plus_Window.cpp:323-327`; `Notepad_plus.cpp:7142-7195`): `-ro`, `-udl=` or `-l`, `-p`
or `-n`/`-c`, `-monitor`, and the session file or Folder as Workspace. A file that did not load
takes none of them and no other document does (`bufID == BUFFER_INVALID`, `:7146-7148`); then the loading time,
the help, the export and the print. A file a folder or wildcard matched takes none of the
per-file flags, as `doOpen` opens it with its defaults. Tests: npp_core's
`app_and_window_flags_are_read`, `position_lands_on_a_character`,
`position_counts_the_code_page_bytes`, `loading_time_lists_each_phase_and_the_total`,
`the_export_is_notepad_plus_plus_json`, `command_line_help_is_notepad_plus_plus_usage`; the
app's `launch_flags` tests (among them
`line_and_column_go_to_the_launch_file_once_it_has_loaded`,
`position_counts_an_ansi_documents_own_bytes`, `the_flags_wait_for_a_slow_load` and
`a_file_that_did_not_load_takes_no_flag`),
`no_plugin_starts_no_plugin`, `the_plugin_message_reaches_plugins_at_launch_and_later`,
`a_localization_flag_starts_with_the_shipped_file`.

New instances get `-multiInst -nosession`, `-l`, `-n` and `-c` (`npp_core::command_line::new_instance`,
VIEW-INST-1). Tests: npp_core's `options_are_read_and_never_taken_for_files`,
`settings_dir_is_read`, `the_flags_of_how_files_open_are_read`,
`notepad_style_takes_the_rest_as_one_file` and `a_new_instance_gets_notepad_plus_plus_arguments`;
the app's `settings_dir_moves_the_settings_tree_for_the_run`,
`an_invalid_settings_dir_is_said_in_the_first_window`,
`a_launch_wildcard_with_r_opens_the_matching_files`, and `command_line`'s
`a_session_or_workspace_launch_opens_no_tab`, `a_workspace_launch_makes_the_folders_roots`,
`full_read_only_starts_every_document_read_only`,
`saving_forbidden_keeps_every_document_read_only_and_unsaved` and
`monitoring_mode_monitors_every_file_opened`.

## tessera-cli (CLI-TOOL-1)

`tessera_cli::parse` reads Notepad++'s flags where they map: `-n<line>`, `-c<column>`, `-l<lang>`,
`-ro` (`FLAG_READONLY`, `winmain.cpp:342, 730`), `-multiInst` (a new window) and `-nosession`
(`winmain.cpp:345, 733`), with values attached as `getParamVal` takes them, `-n 12` apart also
taken for `-n` and `-c`, `--` ending switches and an unknown flag ignored, one whose letter is
no ASCII one (`-é`, `-ñ12`) included, as `getParamVal` compares the one character after the dash
(`winmain.cpp:237`); a malformed `-n` or `-c` is an error the tool names. Test:
`a_multibyte_flag_is_unknown_and_ignored`. A later `-nosession` is taken by the running app as
`COPYDATA_PARAMS` gives it to Notepad++ (`NppBigSwitch.cpp:941`). The commands, the socket and
its checks are MAC-CLI-1's.

The flags of how files open go where Notepad++ sends them. What `COPYDATA_PARAMS` carries
(`CmdLineParamsDTO`, `Parameters.h:223-259`), `-r`, `-openFoldersAsWorkspace`, `-openSession`,
`-udl=` and `-monitor`, is in the open request (`Request::Open::params`, with `-p` and `-pluginMessage=`), and the running app
applies it as `loadCommandlineParams` does (`NppBigSwitch.cpp:946-963`): folders and wildcards
open their files, the one session file loads, and with `-openFoldersAsWorkspace` nothing opens,
as a running Notepad++ drops the names `loadCommandlineParams` returns (only a starting one
launches the panel). Every flag a first Notepad++ reads from its own command line and
`CmdLineParamsDTO` does not carry is not sent to a running app (`winmain.cpp:883-940` sends the
DTO and the file names only): `-multiInst`, `-noPlugin`, `-notabbar`, `-systemtray`,
`-loadingTime`, `--help`, `-alwaysOnTop`, `-fullReadOnly`, `-fullReadOnlySavingForbidden`,
`-monitoringMode`, `-x`, `-y`, `-L`, `-titleAdd=`, `-settingsDir=`, `-qn=`, `-qt=`, `-qf=` and
`-qSpeed` (`winmain.cpp:722-791`).

With no app answering, `tessera-cli` starts one with the whole command line, as a first
Notepad++ reads its own (`winmain.cpp:638-830`; `loadCommandlineParams`,
`Notepad_plus.cpp:7098-7206`): the files and every flag Tessera reads, the ones above and the
DTO's, in the order given (`Launch::args`), `-n 12` as `-n12`, `-z`'s rest as its one file, an
unknown flag left out. The files, `-settingsDir=` and `-qf=` are made absolute against the CLI's
folder, the last two with their enclosing quotes stripped as the app strips them (a lone `"`
leaves nothing, test `a_lone_quote_path_is_empty_as_the_app_reads_it`), since the started app
runs in another folder and Notepad++ reads them against the folder it was started in
(`winmain.cpp:323, 769-778`). So the started app opens the files as its launch's own and
applies their flags in its launch order (CLI-APP-1), and its quote is typed into a new document
after them (CLI-APP-3), with `-openFoldersAsWorkspace` launching Folder as Workspace as a first
Notepad++ instance does. The CLI adds an invocation ID to the command line and its socket open
request. An app with the matching ID reports that launch's result, and `wait` waits for those
files to close. A first-window failure returns an error. If Launch Services reused a process
whose launch has a different ID, that process handles the files from the socket request as an
ordinary open (`winmain.cpp:868-943`). Each invocation keeps its files when starts overlap, and
the matching launch applies its files and quote once, in order. A socket request waits
for the first launch to finish opening its window and applying the file flags. If concurrent
direct launches create two processes, the one that receives the CLI socket serves both open
requests and the other exits before opening a window. Tests:
`a_started_app_gets_the_files_and_how_they_open`, and the app's
`a_started_app_types_the_quote_after_its_file`, which sends the request at ten points of the
launch, `an_open_is_delivered_when_the_socket_belongs_to_another_launch`, and
`an_open_reports_a_first_window_failure`. `-z` and
`-notepadStyleCmdline` are read in the CLI before anything is sent, as `winmain.cpp:712-718`
reads them in the sending process. `-ro` applies only to the named files the request opened.
Tests: `the_flags_of_how_files_open_go_where_notepad_plus_plus_sends_them`,
`a_started_app_gets_every_flag_only_an_instance_reads`,
`a_started_app_gets_open_folders_as_workspace_with_the_folders`, and the app's
`a_folder_or_a_wildcard_opens_the_files_it_matches`, `more_than_two_hundred_files_are_asked_about`,
`udl_and_monitor_apply_to_the_files_named` and
`a_running_app_loads_a_session_file_and_opens_no_folder`.

Of the flags above, a running app gets what `CmdLineParamsDTO` carries (`Parameters.h:222-258`):
`-p<pos>` puts each opened document's caret there as at launch, and `-l`, `-n` and `-c` act on
each named file as at launch (`command_line::Each`, test
`a_later_launch_language_reaches_each_file`), and `-pluginMessage=<text>`
reaches every running plugin as `NPPN_CMDLINEPLUGINMSG` (`NppBigSwitch.cpp:930-937`); a message
counts as a file for `-nosession` and, with no file, opens nothing (`winmain.cpp:902-919`). The
window and app flags (`-noPlugin`, `-notabbar`, `-systemtray`, `-loadingTime`, `-alwaysOnTop`,
`-titleAdd=` and the rest of `Launch::args`) do nothing to a running app, as Notepad++'s DTO has
no field for them;
`-export=functionList` and `-quickPrint` are an error the tool names, since Notepad++ never hands
them to a running instance (`winmain.cpp:823-828`). Test:
`app_flags_reach_a_running_app_as_notepad_plus_plus_hands_them_over`; the app's
`a_later_launch_position_counts_the_files_own_breaks`, `a_plugin_message_alone_opens_nothing`.

## Quotes and ghost typing (CLI-APP-3)

`-qn=<name>`, `-qt=<text>`, `-qf=<file>` and `-qSpeed<n>` (`getEasterEggNameFromParam`,
`getGhostTypingSpeedFromParam`, `winmain.cpp:296-337, 745-746`) type a text into a new document
once the launch's files and the session are open, after Folder as Workspace and before the
loading time (`Notepad_plus_Window.cpp:361-416`), on a task of its own as Notepad++ types on a
thread of its own (`showQuote`, `Notepad_plus.cpp:8669-8678`), so the launch goes on meanwhile.

- **Which.** The first `-qn=`, else the first `-qt=`, else the first `-qf=`, enclosing quotes
  stripped (a lone `"` leaves nothing); an empty value types nothing (`winmain.cpp:300-323`;
  `:361`). None of them is a file to open.
- **`-qn=`** names a row of Notepad++'s quotes table (`quotes[]`, `Notepad_plus.cpp:8033-8316`;
  `npp_core::quotes::table`) by its quoter, ignoring case, or `random` for one at random;
  `Get them all!!!` and an unknown name type nothing (`getQuoteIndexFrom`, `:8635-8655`;
  `showQuoteFromIndex`, `:8662-8667`). The row gives the speed, the language and whether it
  trolls; `-qSpeed` and `-l` do not apply. The table is Notepad++'s, in its order, with
  "Notepad++" read as "Tessera" (the product name, as `COMMAND_LINE_HELP` reads it) and the
  link to Notepad++'s donation page left out of the one quote that has it.
- **`-qt=`** types its text, and **`-qf=`** the UTF-8 text of its file up to the first NUL
  (`getFileContent`, `char2wchar(content.c_str(), SC_CP_UTF8)`, `Notepad_plus_Window.cpp:390-396`),
  a relative path read against the launch's folder (`relativeFilePathToFullFilePath`,
  `winmain.cpp:322-323`). The file is read bound through safe_save, at most 1 MiB: Notepad++ has
  no limit, and a larger file would take days to type; a file that cannot be read, or a larger
  one, types nothing. Both are by "Anonymous #999", rapid unless `-qSpeed1` (slow), `-qSpeed2`
  (rapid) or `-qSpeed3` (speed of light) says otherwise, any other number none (`std::stoi`'s
  leading number; Notepad++ throws on no number, which Tessera takes as none), in `-l`'s language,
  and never troll.
- **How** (`threadTextPlayer`, `Notepad_plus.cpp:8360-8483`; `npp_core::quotes::script`): File >
  New, Encoding > UTF-8 and the language, then each character appended at the end with the caret
  after it, after a wait of `(n + interval[n % 5]) / x * y` ms, `pause[n % 3]` for a space or full
  stop, `n` being `rand() % 200`, `x`/`y` 1/1 slow, 2/1 rapid, 1/0 speed of light; then, unless
  the quoter holds "Anonymous", "\n- " and the quoter, a character at a time. A trolling quote,
  once at most, after a space past its 21st character and when `n % 30` is 20, types one of
  `wtf[]` at full pace and takes it back one of four ways chosen by `rand() % 4` (delete back,
  delete forward from before it, select back a character at a time, select it at once), while the
  typing waits (`threadTextTroller`, `:8486-8592`). The typing stops once another document is
  active (`:8452-8454`). `rand()` is a clock-seeded generator of 15 bits a call, as
  `srand(time(NULL))` seeds C's. Characters are typed whole, where Notepad++ types UTF-16 units.
- `tessera-cli` hands the four flags to an app it starts (`Launch::args`); a running app never
  gets them, as `CmdLineParamsDTO` has no field for them.

Tests: npp_core's `the_table_is_notepad_plus_plus_quotes` (against the clone),
`a_quote_is_named_by_its_quoter`, `the_flags_choose_the_source_and_speed`,
`typing_waits_before_each_character_then_types_the_quoter`, `a_troll_is_typed_and_taken_back`,
`quote_flags_are_read`; the app's `a_quote_text_is_typed_into_a_new_document`,
`a_named_quote_is_typed_with_its_quoter`, `a_quote_file_is_read_and_typed`,
`a_missing_quote_file_types_nothing`.

## Results, Find, and Diff (`MAC-CLI-2`, 0.5.0)

Beyond Notepad++'s flags and `MAC-CLI-1`, `tessera-cli` provides three BBEdit-inspired workflow
subcommands (`docs/specs/bbedit-features/spec.md`, `crates/tessera_cli/tessera.1`):

- **`<cmd> | tessera results [-p|--pattern PATTERN] [-t|--title TITLE]`**: reads up to `MAX_STDIN`
  (8 MiB), sends the caller's working directory (`cwd`) with the bytes, parses `file:line[:col]: msg`
  (or custom Boost regex groups `$1`..`$4`) off the UI thread, and opens clickable diagnostic hits
  in the Search Results panel without reading files on the UI thread.
- **`tessera find <query> <paths...> [-g|--regex] [-e|--extended] [-n|--case] [-w|--word] [--gui]`**:
  searches regular non-symlink files (bounded `O_NOFOLLOW` read up to 16 MiB per file, up to
  10,000 hits) using `npp_core::search` + `uchardet` encoding detection and EOL-aware LF/CRLF/CR
  line numbers; prints `file:line: text` to stdout or opens hits in Search Results with `--gui`.
- **`tessera diff <left> <right>`**: reads both files bounded (32 MiB cap) off the UI thread,
  opens both files in Tessera, and displays a read-only `Diff`-highlighted unified diff tab.
