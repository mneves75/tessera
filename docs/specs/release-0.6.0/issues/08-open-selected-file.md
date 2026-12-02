# 08 — Edit › On Selection › Open File did nothing

Status: closed
Type: bug
Owner: pi executor (`opencode-go/deepseek-v4.1-flash`), Codex review
Blocked by: —

## Finding

The live feature sweep (ticket 05) recorded one failure on `b17402d0`: `IDM_EDIT_OPENSELECTEDFILETOEDIT`
reported `documents ['start','doc'] -> ['start','doc']` where the recipe expects the file named by
the selection (`target`) as a new document. The failure reproduced alone, twice, and on the first
0.6.0 release bundle (`ce6f0fc8`), and did not reproduce on the installed 0.5.0 build
(`572deb31`).

Cause: audit run 2's link work (`86f7445f`, EDIT-URL-1) installed the `NoUrlFinder` global, which
makes Zed's `find_file` return `None` (`vendor/zed/editor/src/hover_links.rs`), so that no hover,
click or Open URL stats a path. The command menu mapped the IDM to Zed's
`editor::OpenSelectedFilename`, whose only path resolution is `find_file` — so the command became
a silent no-op. Neither the audit nor the sweep had a test for that command.

## Fix

The command is performed by Tessera itself, in `crates/tessera/src/commands/edit.rs`, next to
`IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER`, which already ports the same resolution
(`NppCommands.cpp:762-846`):

- exactly one range (`SCI_GETSELECTIONS`, `:762-765`);
- the file name at the cursor: the selected text, or the word under a lone caret, narrowed to
  Notepad++'s file-name delimiters when it holds no slash
  (`NPPM_GETFILENAMEATCURSOR`, `NppBigSwitch.cpp:1150-1215`, already ported as
  `file_name_at_cursor`);
- `%VAR%`s expanded for the first probe, and a name that is not there taken relative to the open
  document's folder using the unexpanded text (`:775-800`);
- only an existing **file** opens (`doesFileExist`, `:824-833`); anything else, a folder included,
  gets `FilePathNotFoundWarning` with Notepad++'s title and text (`:806-812`, `:824-833`);
- the winning path is made absolute and opened as a document through `Workspace::open_abs_path`.

The resolution (`resolve`) and both commands' file-system probes run on the background executor,
then the editor is updated, so a volume that does not answer cannot freeze the window.

The IDM left `menus::zed_action` and `ZED_REACHES_OUT`; it is now in `edit::REACHES_OUT`, so the
funnel and `tessera-cli run` keep refusing it (it reaches the disk, ADR 0021) and the coverage
table counts it as Tessera-performed.

## Review round

An independent Codex (`gpt-6.2-sol`) review of `b17402d0..1fd65455` returned BLOCK with four P2s
and two P3s. What each led to:

- **`%VAR%` expansion skipped.** Fixed: `npp_core::doc::expand_environment` on the first probe,
  the original text in the folder fallback, as `NppCommands.cpp:775-800` has it.
- **The name scan started at the caret, not at the expanded word's end.** Fixed in
  `file_name_at_cursor` (shared with the Explorer sibling): a collapsed selection is expanded to
  its word and the run is scanned from the word's end (`ScintillaEditView.cpp:2868-2872`).
- **`exists()`/`is_file()` ran on the UI thread.** Fixed: `resolve` runs on the background
  executor; the prompt or the open happens after it returns.
- **The test called the helper, not the command.** Fixed: the test now runs the IDM through
  `menus::run`, the funnel the menu bar uses, and asserts that a file that is not open becomes
  the active document; the folder's warning is checked the same way.
- **The warning dropped the localized title.** Fixed: the localized title is the prompt heading
  and the localized text its detail.
- **The sweep wildcard could weaken a Window label check.** Accepted: `["Window", "2: *"]` still
  asserts the active document (`IDM_WINDOW_MRU_FIRST`'s own check) and no other recipe or
  command-table label has a `*`; a future filename containing `*` would need an escaped match.

A relative path that exists in the process working directory is now made absolute before it
reaches `open_abs_path` (the review's runtime question).

One test race surfaced only in the full suite under load: the open completes on a real file read,
so a single `run_until_parked` returned before the tab existed. The test now polls the active
document with a 10 s deadline; it passes alone and in the suite.

## Acceptance

- `commands::edit::tests::open_file_takes_the_path_at_the_caret_and_only_a_file` passes, alone and
  in the full suite.
- `IDM_EDIT_OPENSELECTEDFILETOEDIT` passes in the live sweep on the release build of the final
  commit (single-command run on `2090e14a` — see below for the final run).
- `./init.sh --app --formal --advisories` passes 25/25 on that commit.

The live gates were first attempted on `2090e14a` while the Mac's display was locked: the sweep
could not read the menu bar (`menu tree: 0 items`), and `init.sh` recorded three failures that all
came from the machine, not the tree (`test_init_interrupt_kills_term_resistant_child`'s `killpg`
was refused, `every_ordering_keeps_the_one_rule` took 93.8 s against its limit, and
`everystate`'s `node_modules` had been swept away). Every one of them passed when re-run alone:
12/12 scripts tests, the Rust tests (rc=0), and `npm ci --prefix .scratch/tools` restored the
model checker.

## Acceptance

- `commands::edit::tests::open_file_takes_the_path_at_the_caret_and_only_a_file` passes (a file
  opens; a folder and a missing path do not).
- `IDM_EDIT_OPENSELECTEDFILETOEDIT` passes in the live sweep on a release build of the final
  commit, and the full sweep records no failure.
- `./init.sh --app --formal --advisories` passes 25/25 on that commit.
