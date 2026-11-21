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
| `-n<line>` | `getNumberFromParam('n')`, `winmain.cpp:284-294, 759`; applied at `Notepad_plus.cpp:7162-7187` | the front document's caret goes to the line once the session is restored (`commands::apply_command_line`) |
| `-c<column>` | `getNumberFromParam('c')`, `winmain.cpp:760` | the column on that line, counted in bytes, not Scintilla's `SCI_FINDCOLUMN` with tabs expanded (VIEW-INST-1) |
| `-l<lang>` | `getLangTypeFromParam`, `winmain.cpp:267-273` | the front document's language, by its `langs.xml` name |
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

A file a folder or wildcard matched takes none of `-ro`, `-udl=` or `-monitor`, as `doOpen`
opens those with its defaults (`NppIO.cpp:545-547`); the run's modes still hold for it.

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
taken for `-n` and `-c`, `--` ending switches and an unknown flag ignored; a malformed `-n` or
`-c` is an error the tool names. A later `-nosession` is taken by the running app as
`COPYDATA_PARAMS` gives it to Notepad++ (`NppBigSwitch.cpp:941`). The commands, the socket and
its checks are MAC-CLI-1's.

The flags of how files open go where Notepad++ sends them. What `COPYDATA_PARAMS` carries
(`CmdLineParamsDTO`, `Parameters.h:223-259`), `-r`, `-openFoldersAsWorkspace`, `-openSession`,
`-udl=` and `-monitor`, is in the open request (`Request::Open::opening`), and the running app
applies it as `loadCommandlineParams` does (`NppBigSwitch.cpp:946-963`): folders and wildcards
open their files, the one session file loads, and with `-openFoldersAsWorkspace` nothing opens,
as a running Notepad++ drops the names `loadCommandlineParams` returns (only a starting one
launches the panel). `-fullReadOnly`, `-fullReadOnlySavingForbidden` and `-monitoringMode` are
not sent to a running app; they go to the app `tessera-cli` starts (`Launch::modes`), and so
does `-openFoldersAsWorkspace` with its folders (`Launch::workspace`), so a started app launches
Folder as Workspace as a first Notepad++ instance does. `-z` and
`-notepadStyleCmdline` are read in the CLI before anything is sent, as `winmain.cpp:712-718`
reads them in the sending process. `-ro` applies only to the named files the request opened.
Tests: `the_flags_of_how_files_open_go_where_notepad_plus_plus_sends_them`,
`a_started_app_gets_open_folders_as_workspace_with_the_folders`, and the app's
`a_folder_or_a_wildcard_opens_the_files_it_matches`, `more_than_two_hundred_files_are_asked_about`,
`udl_and_monitor_apply_to_the_files_named` and
`a_running_app_loads_a_session_file_and_opens_no_folder`.

## Not read

Every other `FLAG_*` of `winmain.cpp:340-362` (`-noPlugin`, `-notabbar`, `-systemtray`,
`-loadingTime`, `--help`, `-alwaysOnTop`, `-export=functionList`, `-quickPrint`, `-titleAdd=`,
`-pluginMessage=`) and the one-letter `-p`, `-x`, `-y` and `-L` (`winmain.cpp:761-763`,
`:275-282`) are skipped by the app.
