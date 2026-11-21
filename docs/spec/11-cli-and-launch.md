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

New instances get `-multiInst -nosession`, `-l`, `-n` and `-c` (`npp_core::command_line::new_instance`,
VIEW-INST-1). Tests: npp_core's `options_are_read_and_never_taken_for_files`,
`settings_dir_is_read` and `a_new_instance_gets_notepad_plus_plus_arguments`; the app's
`settings_dir_moves_the_settings_tree_for_the_run` and
`an_invalid_settings_dir_is_said_in_the_first_window`.

## tessera-cli (CLI-TOOL-1)

`tessera_cli::parse` reads Notepad++'s flags where they map: `-n<line>`, `-c<column>`, `-l<lang>`,
`-ro` (`FLAG_READONLY`, `winmain.cpp:342, 730`), `-multiInst` (a new window) and `-nosession`
(`winmain.cpp:345, 733`), with values attached as `getParamVal` takes them, `-n 12` apart also
taken for `-n` and `-c`, `--` ending switches and an unknown flag ignored; a malformed `-n` or
`-c` is an error the tool names. A later `-nosession` is taken by the running app as
`COPYDATA_PARAMS` gives it to Notepad++ (`NppBigSwitch.cpp:941`). The commands, the socket and
its checks are MAC-CLI-1's.

## Not read

Every other `FLAG_*` of `winmain.cpp:340-362` (`-noPlugin`, `-fullReadOnly`,
`-fullReadOnlySavingForbidden`, `-notabbar`, `-systemtray`, `-loadingTime`, `--help`,
`-alwaysOnTop`, `-openSession`, `-r`, `-export=functionList`, `-quickPrint`,
`-notepadStyleCmdline`, `-openFoldersAsWorkspace`, `-titleAdd=`, `-udl=`,
`-pluginMessage=`, `-monitor`, `-monitoringMode`) and the one-letter `-p`, `-x`, `-y` and `-L`
(`winmain.cpp:761-763`, `:275-282`) are skipped by the app.
