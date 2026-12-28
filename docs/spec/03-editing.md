# 03 — Editing: views, tabs and buffer lifecycle (M2)

Sources at tag `v8.9.9`, paths under `PowerEditor/src/`. Tessera's mechanisms are Zed v1.28.1's
(`e8bc16a`), paths under Zed's `crates/`; the design is ADR 0015 and the plan
[docs/specs/m2-lifecycle/plan.md](../specs/m2-lifecycle/plan.md). A mechanism marked (R) was read,
not run, and has a probe in the plan's ticket 2; a failing probe selects the fallback the ADR names.
Every rule is unverified until its fixture exists ([14-conformance.md](14-conformance.md)). Editing commands proper (selection, column mode,
line operations) are added to this chapter in M5.

## Window model (VIEW-WIN-1)

Notepad++ is one window with two views (main = 0, sub = 1), each with its own tab bar
(`Notepad_plus.h`, `_mainDocTab`/`_subDocTab`). The default is one instance (`monoInst`,
`Parameters.h:857`); a second launch hands its files to the running one.

Tessera: one workspace window holds both views. Opening a file never creates a window; it adds a
tab. macOS window tabbing is disabled (the tabs are Notepad++'s tab bars inside the window).
Closing the workspace window runs the quit sequence (VIEW-QUIT-1) and terminates the app, as
closing Notepad++'s window exits it. This replaces M1's one-window-per-file behavior.

## Views and tabs (VIEW-TAB-1)

- The sub view is hidden until a document is moved or cloned into it.
- New tabs are appended at the end of the target view's tab bar (`DocTabView.cpp:74–94`,
  `TCM_INSERTITEM` at `_nbItem`). File > New and Open target the active view, even when an
  earlier tab is active. Tessera sets this default in Zed's pane insertion policy. Test:
  `new_tabs_append_when_an_earlier_tab_is_active`.
- Activating a tab is `Notepad_plus::activateBuffer` (`Notepad_plus.cpp:5262`): in snapshot mode it
  first snapshots the outgoing buffer (`5265–5270`, see VIEW-SNAP-1), reloads a buffer flagged
  "needs reload", shows the buffer, then checks the file on disk (VIEW-EXT-1).
- Switching the focused view also snapshots first (`Notepad_plus.cpp:5065–5069`,
  `NppNotification.cpp:950–975`).

## Move and clone (VIEW-MOVE-1)

`Notepad_plus::docGotoAnotherEditView` (`Notepad_plus.cpp:5178–5260`). Commands
`IDM_VIEW_GOTO_ANOTHER_VIEW` (10001) and `IDM_VIEW_CLONE_TO_ANOTHER_VIEW` (10002); dragging a tab
onto the other view moves it, with Ctrl (Tessera: ⌥) it clones (`NppNotification.cpp:797`).

1. Move is a no-op when the tab is the only one in its view and the other view is hidden.
2. If the other view already shows the buffer, activate it there. Otherwise add it to the other
   view, copying the caret and scroll position from the source view, then activate it.
3. Show the other view if it was hidden.
4. Move only: close the buffer in the source view (`doClose`, VIEW-CLOSE-1).
5. Focus goes to the destination view. A pinned buffer stays pinned and goes to the start of the
   tab bar, after the pinned tabs already there (`Notepad_plus.cpp:5244-5249`; `tabToStart` stops
   at a pinned tab, `TabBar.cpp:486-502`, `:1892`). Tessera inserts it at the other pane's pinned
   count and raises that count (test `a_pinned_document_arrives_pinned_in_the_other_view`), also
   in the view a Move or Clone makes when the other is hidden, where it is the only, pinned, tab
   (test `a_pinned_document_arrives_pinned_in_a_new_view`).

A clone shares text and undo with its original: one buffer, two views.

A Move or Clone sent while a clone is still making the sub view waits for it and then runs, as
Notepad++ runs commands one after another, so a second request finds that view (test
`two_queued_clones_make_one_sub_view`).

Tessera: the views are Zed's two panes, the first pane the main view
(`commands::view::to_other_view`). The other view is the first pane that is not the active one; when
there is none, Move and Clone split the active pane to the right, or downward when `config.xml`'s
`ScintillaViewsSplitter` is `horizontal` (`Notepad_plus.cpp:500-504`, `menus::split_direction`)
(`Workspace::split_and_move`, `split_and_clone`), so there are never more than two. Move is
`workspace::move_item` (`workspace/src/workspace.rs:12521`), which removes a view emptied
by the move, as Notepad++ hides it; Clone is the editor's `clone_on_split`
(`editor/src/items.rs:880`), a second `Editor` on the same `Buffer` entity, so text and undo are one
(probe `clone_shares_text_and_undo`), with the selections and scroll position copied. Rule 2 finds
the document in the other view by its `Buffer` entity. Not done: rule 5; a pinned document
arrives unpinned at the end of the other view's tab bar. Tests:
`move_goes_to_the_other_view_from_either_view`, `clone_goes_to_the_other_view_from_either_view`,
`moving_the_only_tab_to_a_hidden_view_does_nothing`.

## Buffer references (VIEW-REF-1)

- Each view attached to a buffer is a reference; per-view caret/scroll position and fold states are
  stored per reference (`Buffer::addReference`/`removeReference`, `Buffer.cpp:748–772`).
- When the last reference goes, the document is released and the buffer destroyed
  (`FileManager::closeBuffer`, `Buffer.cpp:926–939`).
- Tessera: a reference is a Zed item. Each pane's `Editor` on a buffer is one reference with its
  own caret, scroll and folds, over one `language::Buffer` entity per document; Tessera keeps no
  reference count of its own. Removing an item raises `pane::Event::RemovedItem`
  (`workspace/src/pane.rs:336`); Tessera's state rules (the payload deletion of VIEW-CLOSE-1 rule 3,
  the recent-files entry of rule 8) run there once no pane holds an item for the buffer.

## Opening (VIEW-OPEN-1)

`Notepad_plus::doOpen` (`NppIO.cpp:213–440`) and `loadBufferIntoView` (`Notepad_plus.cpp:4921–4958`):

1. A path already open returns that buffer, which is activated; no second buffer is created
   (`NppIO.cpp:305–328`). It is activated in the current view if that view has it, otherwise in the
   other view, which then becomes the current one; it is never cloned
   (`switchToFile`, `Notepad_plus.cpp:5993–6015`). Names are compared case-insensitively (`_wcsicmp`,
   `Buffer.cpp:2468–2482`). Tessera compares canonical paths (symlinks resolved), case-insensitively
   only when the volume is case-insensitive.
2. A path that does not exist, in a folder that does: ask `"<path>" doesn't exist. Create it?`
   (`CreateNewFileOrNot`, `NppIO.cpp:364–378`); Yes creates an empty file and opens it, No does
   nothing (`NppIO.cpp:380–396`, `CreateNewFileError` when the create fails). Missing folder:
   error `"<path>" cannot be opened: Folder "<dir>" doesn't exist.` (`OpenFileNoFolderError`,
   `NppIO.cpp:398–417`), and nothing opens (`:419–429`). Tessera creates the file through
   `fs::write_chosen` against the `FileBinding::destination` taken as the question opens: an
   exclusive create in the real folder, refused for a path a document claims. A file that
   appeared at the path while the question was open is not touched, and is opened as it is. A
   launch whose every file is declined keeps its window's untitled document. In the Rust app
   the app's command line and `tessera-cli open` and `wait` reach this rule
   (`documents/missing.rs`, `settle_missing`). Tests: `a_missing_file_asks_and_yes_creates_it_empty`,
   `a_missing_file_asks_and_no_opens_nothing`,
   `a_missing_file_in_a_missing_folder_is_refused_with_a_message`,
   `a_missing_file_that_appears_while_the_question_is_open_is_opened_as_it_is`,
   `a_missing_file_with_wait_asks_and_waits_on_the_new_file`,
   `a_missing_file_in_a_new_window_answered_no_keeps_new_1` (`cli_server.rs`),
   `a_missing_file_argument_does_not_stop_the_launch` and
   `a_missing_file_launch_answered_no_opens_new_1` (`main.rs`).
3. If the target view has exactly one tab and its buffer is untitled and not dirty, the opened
   buffer takes that tab and the untitled buffer is closed (`Notepad_plus.cpp:4931–4952`), unless
   `dontClose`. Its one `true` caller is File > New (`fileNew`, `NppIO.cpp:2421`, "we want
   multiple new files if possible"); every `doOpen` passes `false` (`NppIO.cpp:489`), so File >
   Open, Finder, a drop, the command line, a running app's `COPYDATA_PARAMS` and a session's
   files (`loadSession`, `NppIO.cpp:2541-2547`) all replace it, as does a document moved to the
   other view (`Notepad_plus.cpp:5215`). Tessera does this when a pane gains a document with a
   file while its only other tab is a clean untitled one (`replace_clean_untitled` in `main.rs`,
   on Zed's `pane::Event::AddItem`); a new untitled document (New, a quote's, `tessera -`'s)
   never replaces, and a session placeholder for a missing file is no untitled document
   (`Buffer.cpp:1898-1902` names it after the file). Tests: `finder_replaces_a_lone_clean_new_1`,
   `file_open_replaces_a_lone_clean_new_1`, `tessera_cli_replaces_a_lone_clean_new_1`,
   `new_keeps_a_lone_new_1` and `a_dirty_new_1_keeps_its_tab` (`open_order_tests.rs`).
4. Opening a session file or workspace file from the open path is deferred to M6.
5. Several files open one after another in the order given, each tab after the one before, and
   the last is active: the command line (`loadCommandlineParams`, `Notepad_plus.cpp:7141-7146`),
   File > Open's choice (`fileOpen`, `NppIO.cpp:2400-2404`) and a drop
   (`Notepad_plus.cpp:4754-4766`) call `doOpen` per file in that order. Tessera loads the files
   at once but adds their tabs in the order given, not in the order their loads finish
   (`Workspace::open_paths`, vendored; portability ledger), for the launch, File > Open, Finder
   (`application:openFiles:`), a drop on a pane and `tessera-cli open`. A file already open
   keeps its tab where it is (rule 1). Tests: `the_launch_opens_the_files_in_the_order_given`,
   `finder_opens_the_files_in_the_order_given`, `file_open_opens_the_files_in_the_order_chosen`,
   `a_drop_opens_the_files_in_the_order_dropped` and
   `tessera_cli_opens_the_files_in_the_order_given` (`open_order_tests.rs`).

Files reach this path from File > Open, the Dock, Finder (Open With, drag onto the icon or window)
and command-line arguments; all of them go through VIEW-OPEN-1.

## Open File on the selection (EDIT-SELOPEN-1)

Edit > On Selection > Open File (`IDM_EDIT_OPENSELECTEDFILETOEDIT`) does nothing unless the editor
holds exactly one range: `SCI_GETSELECTIONS != 1` returns (`NppCommands.cpp:762-765`), which a
lone caret passes and a rectangular selection does not. It reads the file name at the cursor
(`:770-774`): the selected text, or with a lone caret the word under it. A name holding `/` or
`\` is the whole name; otherwise the run around the caret between Notepad++'s delimiters
(` \t[("<>` before, ` \t:()[]<>"` after) (`NPPM_GETFILENAMEATCURSOR`,
`NppBigSwitch.cpp:1150-1215`). Expanding a lone caret to its word leaves the caret at the word's
end, and the run is scanned from there (`getSelectedTextToWChar`,
`ScintillaEditView.cpp:2868-2872`). The name's `%VAR%`s are expanded for the first probe
(`NppCommands.cpp:775-790`); a name that is not a path there is taken relative to the open
document's folder (`:790-800`). A path that is not an existing file gets
`FilePathNotFoundWarning`, "The path you're trying to open doesn't exist." under "Open Path"
(`:824-833`); a folder is not a file, so it is refused here, while Explorer's sibling command
tests for a path and opens it (`:806-812`). The file opens as a document: Notepad++ launches a
second instance with it (`:836-843`), Tessera opens it in the window it has. The probes run off
the UI thread, so a volume that does not answer leaves the editor responsive, as `Fs::load` does.

Tessera: `commands/edit.rs` (`open_selected_path` and the `resolve` it shares with
`IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER`, over `file_name_at_cursor`; test
`open_file_takes_the_path_at_the_caret_and_only_a_file` goes through the menu funnel). It
replaced Zed's `editor::OpenSelectedFilename`, whose resolution, `find_file`, EDIT-URL-1's
`NoUrlFinder` turns into nothing: the command did nothing at all from audit run 2 until the live
sweep found it (`docs/specs/release-0.6.0/issues/08-open-selected-file.md`).

## Closing (VIEW-CLOSE-1)

`Notepad_plus::fileClose` (`NppIO.cpp:1139–1185`), `doClose` (`852–966`), `removeBufferFromView`
(`Notepad_plus.cpp:4960–5035`):

1. No prompt when the buffer is untitled and empty, or still shown in the other view (a clone).
2. A dirty buffer asks *Save file "<name>"?* Yes / No / Cancel; Cancel aborts; Yes saves (a failed
   or cancelled save aborts the close).
3. In snapshot mode the close deletes the buffer's snapshot payload, unless it is a clone.
4. The only tab of a view cannot be closed when it is a clean untitled `new N`
   (`Notepad_plus.cpp:4972–4980`; `doClose` gets `false` there and removes nothing, `NppIO.cpp:918`).
5. Closing the active tab activates, by default (`_styleMRU = true`, `Parameters.h:782`), the most
   recently used other tab of that view; with MRU off, the tab now at the same index, or the
   previous one when the closed tab was last.
6. Closing the only tab of a view puts a fresh `new N` in its place (`Notepad_plus.cpp:4984–4992`);
   no view is ever empty, so Tessera never shows Zed's welcome page.
7. If the view now holds a single clean untitled tab and the other view is visible, the view hides
   (`canHideView`, `Notepad_plus.cpp:4898–4908`).
8. An existing file goes to the recent-files list once no view holds it.
9. *Exit on close of last tab* (`TAB_QUITONEMPTY`, off by default) quits when the last tab closes
   (`NppIO.cpp:957-964`); in Tessera it closes that window, and quits only in the last one.

Close All, Close All But Current, Close All to the Left / Right, Close All Unchanged and Close All
But Pinned (`IDM_FILE_CLOSEALL*`, `menuCmdID.h:26–50`) use the same rules per buffer; with more than
one dirty buffer the prompt adds *Yes to all* / *No to all* (`fileCloseAll`, `NppIO.cpp:1204–1400`).

Close All and Close All But Pinned ask over both views before closing (`crates/tessera/src/commands/close.rs`):

- **Close All** (`fileCloseAll`, `NppIO.cpp:1204-1381`) asks about each unsaved document once, the
  main view's tabs left to right and then the sub view's not yet asked (`uniqueBuffers`, `:1213`),
  so a clone is one question. Cancel or a failed save closes nothing. Then every tab closes, pinned
  ones included, the other view first and each view right to left (`:1355-1378`).
- **Close All But Pinned** (`fileCloseAllButPinned`, `NppIO.cpp:1512-1544`, through
  `fileCloseAllGiven`, `:1383-1458`) asks about each view's unpinned tabs right to left, main view
  first. Cancel or a failed save stops the questions, and the tabs answered so far close.
- The question names the file's path, or the untitled tab's name, and its buttons are
  `IDD_DOSAVEORNOTBOX`'s (`Notepad_plus.rc:1446-1458`): Yes, No, Cancel, and *Yes to all* and
  *No to all* when more than one document is unsaved. *No to all* closes the rest unasked.

Tessera (R), by close path:

- Every close of one document, the File menu's other closes, Quit and window close run Tessera's
  close sequence, except as the last bullets say. A dirty buffer asks Notepad++'s question (`doSaveOrNot`, `Notepad_plus.cpp:2585`, the string at `:2613`). Yes saves
  through `Pane::save_item` (`workspace/src/pane.rs:2256`); No removes the tab through
  `Pane::remove_item` (`pane.rs:2106`), which does not reload; Cancel stops the sequence.
- Dirty means `Buffer::has_unsaved_edits()` (`language/src/buffer.rs:2518`), not `is_dirty()`:
  that one is false for any read-only buffer (`buffer.rs:2534–2537`), so edits made before
  Read-Only would be closed unasked.
- One document's close is `fileClose` (`NppIO.cpp:1139-1185`) on every path
  (`commands::close`): File › Close and its ⌘W (`IDM_FILE_CLOSE`, `NppCommands.cpp:394-397`), the
  tab menu's Close (which sends `IDM_FILE_CLOSE`), and macro playback of it; the tab's close
  button, middle click and double click are `TCN_TABDELETE` (`TabBar.cpp:1120-1132`,
  `:1204-1229`; `NppNotification.cpp:858-877`), which the vendored pane hands to Tessera through
  the `TabBarLook` close hook. The unsaved tab is shown first, Yes on a read-only document is
  refused in ENC-RO-1's words and keeps the tab, and a pinned tab closes too, since neither
  `fileClose` nor `TCN_TABDELETE` checks the pin. Zed's `CloseActiveItem` is no longer sent by
  any Tessera path. Tests: `file_close_asks_notepad_s_question`, `cmd_w_asks_notepad_s_question`,
  `the_close_button_asks_notepad_s_question`, `a_middle_click_asks_notepad_s_question`,
  `the_tab_menu_s_close_asks_notepad_s_question`, `closing_a_read_only_tab_asks`.
- Quit and window close are `fileCloseAll(false, false)` (`NppBigSwitch.cpp:2964`,
  `NppIO.cpp:1204-1400`), Close All's sequence over every window (`close::close_all_windows`):
  `Save file "<path>" ?` for each unsaved document, with Yes to all and No to all while more than
  one is unsaved, counted again at each question (`getNbDirtyBuffers`, `:1270`). Cancel, or a
  save refused or failed, stops the quit or close and closes nothing (`:1264`, `:1277-1278`).
  Then every tab closes, and Zed's `prepare_windows_to_quit` or `close_window` asks, in Zed's
  words, only about a document still unsaved: a backstop that asks nothing after Tessera's
  questions. No prompt builder rewords Zed's question: `App::set_prompt_builder`
  (`gpui/src/app.rs:3102`) is called only by the probe `zed_close_question_shows_notepad_wording`
  (`seams.rs`). Tests: `quit_asks_notepad_s_question_about_every_unsaved_document`,
  `quit_yes_saves_and_no_leaves_the_file`, `quit_stops_at_a_refused_save_and_keeps_the_text`,
  `closing_a_window_asks_notepad_s_question`,
  `close_all_counts_the_unsaved_documents_at_each_question`.
- Zed's *Don't Save* reloads the buffer before closing (`SaveIntent::Skip`, `pane.rs:2268–2276`).
  Tessera's No never does, and text typed while such a reload reads the file keeps the tab
  (`dont_save_then_typing_during_its_reload_keeps_the_tab`, plan ticket 6).
- Rule 5 is Zed's `tabs.activate_on_close`: MRU is `"history"` (`pane.rs:2164`), MRU off is
  `"neighbour"` (`pane.rs:2175`: the tab now at the closed index, else the previous one).
- Rules 6 and 7 with two panes: the plan's probe `emptied_pane_is_removed` decides how an emptied
  pane maps to the fresh `new N` and the hidden view.

## Save All's question (FILE-SAVEALL-1)

Save All with no unsaved document does nothing; with only the active one unsaved it saves it
with no question (`fileSaveAll`, `NppIO.cpp:1958-1968`). Otherwise, while `config.xml`'s
`SaveAllConfirm` is `yes` (the default, `Parameters.h:764`), it first asks "Are you sure you
want to save all modified documents?" with Yes, Always yes and No (`IDD_DOSAVEALLBOX`,
`Notepad_plus.rc:1460-1470`; text `AboutDlg.cpp:983`). No saves nothing; Always yes saves and
sets `SaveAllConfirm` to `no`, which Preferences' MISC page shows unchecked
(`fileSaveAllConfirm`, `NppIO.cpp:1907-1934`). The count is per view, so a document in both
views is two (`getNbDirtyBuffer`, `:1936-1955`). Tessera: `menus::saving_all`, test
`save_all_asks_first`.

## External change detection (VIEW-EXT-1)

Tessera-only exceptions that touch this section and VIEW-CLOSE-1: the save-time question of
MAC-SAVE-2 and the rescue copy of MAC-RESCUE-1 ([12-macos-integration.md](12-macos-integration.md)).

`Buffer::checkFileState` (`Buffer.cpp:430–602`):

- Untitled buffers and buffers in monitoring (tail -f) mode are never checked.
- Only the **last-write time** is compared, in either direction: any difference sets
  `DOC_MODIFIED` and stores the new time. Size is not compared.
- File gone → `DOC_DELETED`, buffer marked dirty, time cleared. File back → `DOC_MODIFIED`.
- A change of the file's read-only attribute updates the buffer's read-only state.

When it runs: on app activation (`WM_ACTIVATEAPP` → `NPPM_INTERNAL_CHECKDOCSTATUS`,
`NppBigSwitch.cpp:2485–2502`), on tab activation (`Notepad_plus.cpp:7080–7088`), and once after
launch in snapshot mode (`Notepad_plus_Window.cpp:436–441`).

Tessera (`documents/external_change.rs`) runs its own `stat` of each checked file on window
activation (`Context::observe_window_activation`, `gpui/src/app/context.rs:410`; GPUI has no
app-level activation hook) and on the workspace's `Event::ActiveItemChanged`, which a tab or pane
activation raises. The rules of `checkFileState`, the setting and the reaction are pure functions
in `npp_core/src/file_state.rs`, and the new time is recorded before the question is asked. The
time is compared at `FILETIME`'s 100 ns, so a time a session recorded compares equal. The
read-only attribute is the owner's write bit, as File › Set Read-Only toggles it. A document's
time is taken when Tessera reads or saves it. Zed's `DiskState`, which follows its file watcher, decides nothing: it lags the watcher.
Zed's own silent reload on `BufferEvent::ReloadNeeded` (`language/src/buffer.rs:1809`, `:3130`,
handled at `project/src/project.rs:4130`) is refused by Tessera's load door (M1's
`Documents::reload`) unless Tessera armed that reload (`Documents::arm_reload`) or the bytes are
the ones Tessera last wrote; Zed's reload task then ends at the failed read
(`load_bytes_task.await?`, `buffer.rs:1709`) with the buffer untouched (probe
`unarmed_load_leaves_buffer_untouched`; test `zeds_watcher_reload_waits_for_the_check`).
Zed starts that reload in a task, and `Buffer::reload` takes the version its guard compares
(ADR 0016) only when it is called, so a key typed in between would count as reloaded over, after
Tessera's own save or after a Yes whose reload the watcher's arrives during. Tessera's patch of
that task (`project/src/project.rs`, `ReloadNeeded`) calls `reload` only while the buffer is still
not dirty; a buffer dirty by then is left to the question above, as Notepad++ never reloads a
dirty buffer unasked (`Notepad_plus.cpp:6808-6935`) (finding R1, `docs/formal/FINDINGS-save.md`;
tests `a_key_typed_before_the_watcher_reload_starts_is_kept`,
`a_key_typed_after_yes_survives_a_late_watcher_reload`).

Setting `<GUIConfig name="Auto-detection">` (`Parameters.cpp:6169–6196`), default `yes`:

| Value | Scope | Silent reload of clean buffers | Scroll to end after reload |
|---|---|---|---|
| `no` | off | | |
| `yes` | current file of each visible view | no | no |
| `auto` | current | yes | no |
| `Update2End` | current | no | yes |
| `autoUpdate2End` | current | yes | yes |
| `yesOld`, `autoOld`, `Update2EndOld`, `autoUpdate2EndOld` | all open files | as above | as above |

"Current file" checks the active buffer of the active view and of the other view when visible
(`FileManager::checkFilesystemChanges`, `Buffer.cpp:850–882`).

Reaction (`Notepad_plus::notifyBufferChanged`, `Notepad_plus.cpp:6808–6935`):

- `DOC_MODIFIED`, clean buffer with silent reload on: reload. Otherwise ask
  `"<path>" This file has been modified by another program. Do you want to reload it?`; a dirty
  buffer gets `... reload it and lose the changes made in Notepad++?` with **No** as the default
  (`doReloadOrNot`, `2650–2668`). Yes reloads (then scrolls to the end with `…2End`); No marks the
  buffer dirty and out of sync with the disk.
- `DOC_DELETED`: ask `The file "<path>" doesn't exist anymore. Keep this file in editor?`
  (`doCloseOrNot`, `2669–2678`). Yes keeps it (dirty); No closes it in both views without a save
  prompt.
- Tessera's dialog strings replace "Notepad++" with the product name.
- Tessera's Yes reloads through Zed's `Buffer::reload`, patched (ADR 0016): text typed while the
  file is read is kept, never overwritten, and the dirty question is then asked.
- Tessera's No keeps the buffer dirty in Tessera's registry and acknowledges the new time
  through `Buffer::did_reload` (`buffer.rs:1777`) with the saved version kept, so Zed's own conflict
  state does not ask again (probe `acknowledged_time_silences_zeds_conflict`).
- Several files that changed are asked about one at a time, in tab order. Each file's reaction
  is decided in its own turn, from whether its buffer is dirty then: text typed into a later
  file while an earlier one is asked about or reloaded gets the dirty question, never a silent
  reload, and so does text typed while its own question waited. Notepad++ checks, asks and
  reloads synchronously, so neither race exists there.
- Tests: `every_auto_detection_value` and `reactions` (npp_core), and in
  `documents::external_change::tests` one per value or pair of values (`no_never_checks`,
  `yes_asks_and_yes_reloads`, `auto_reloads_clean_and_asks_dirty`,
  `update2end_asks_then_goes_to_the_end`, `auto_update2end_reloads_to_the_end`,
  `old_values_check_every_file`, `yes_old_asks_for_each_file`), plus
  `tab_activation_checks_that_file`, `a_deleted_file_is_kept_or_closed`,
  `the_read_only_attribute_follows_the_file`, `a_queued_reload_asks_when_its_buffer_became_dirty`
  and `an_edit_during_its_own_reload_asks`.

macOS-only rules for these questions. Notepad++'s questions are application-modal message boxes,
so none of this has an upstream line. Tessera's rules (first written 2026-11-12 for the Swift build,
after verification round 6's A10 event, where a question destroyed without an answer held the gate
and refused New, Close, Save and Quit until Force Quit):

- Every question is GPUI's window prompt (`Window::prompt`), an `NSAlert` sheet
  (`gpui_macos/src/window.rs:1804`); Tessera installs no prompt builder. Document Open and Save
  As use AppKit panels with the format controls in MAC-OPEN-1.
- Questions and panels pass one prompt gate and begin one at a time; GPUI refuses a second prompt
  while one is being built in a window (`gpui/src/window.rs:6970`). An error alert is not a
  question and is not held by the gate.
- A question ended without an answer releases the gate with its safe answer: the one that keeps
  text.
- *Keep this file in editor?* closes the buffer only for its **No** button. Ended any other way,
  for example by its window closing, it keeps the file, as it does when there is no window to ask
  on. Its No is the answer that loses text.
- New (File > New, and the tab bar's button and double-click) is refused silently while a question
  owns the workspace, as Close is. No "busy" alert is stacked over the question.

Tessera safety addition (hardening K1, K7, K7.1 and K7.2; Notepad++ has no equivalent and rewrites
whatever the path names at save time): Save stays bound to the file that was opened.

- The binding is the device and inode of the file whose bytes the buffer holds and of its real
  folder, and the file's resolved name in that folder (a link at the path followed), taken from the descriptors that read them (load, reload: the folder opened with
  `O_NOFOLLOW_ANY` after the path is resolved, the file with `openat` from it) or wrote them
  (save), never from a later look at the path. Keep at the deletion question records the
  acknowledged absence in that bound folder. A later Save can recreate it while the name is
  still vacant (MAC-SAVE-2). Bytes
  that came from no file (a snapshot payload restored under the file's name) bind to what the path
  names at restore: that file and folder, or no file there; when even that cannot be looked up,
  no file in no known folder, so any folder or file found later is a change.
- At Save the path is resolved once, to a real folder and a final name, and the folder is opened
  with `O_NOFOLLOW_ANY` (a link put anywhere in the resolved path fails the open). Its device and
  inode must be the bound folder's before anything else, so a hard link to the bound file in
  another folder swapped in for this one is refused; then the resolved name must be the bound
  name, byte for byte, so a link put at the path to a hard link of the bound file in the same
  folder, and taken away once resolution named it, is refused too, and so is a canonically
  equivalent spelling of the name stored with other bytes (hardening K8, N5). Everything after goes through that
  descriptor. The entry at the name is opened without following links. A different folder, a
  different file, no file where one was recorded, or a file where a deletion was recorded
  (VIEW-EXT-1's "file back"), is an external change: nothing is written, the buffer
  stays dirty, its status becomes *modified* (or *deleted*), and the question above for that status
  is asked inside the save's own prompt gate. A *No* keeps the edits; the binding is not moved, so
  the next Save asks again until the user reloads or uses Save As.
- A symbolic link that is there at Save is followed once by the resolution (ENC-SAVE-1), so a link
  that was there at load still reaches its target; a link swapped in afterwards resolves to a file
  with another identity and is refused.
- An editor-style atomic replacement by the same user (a new inode at the same path) is such a
  change too, as MAC-SAVE-2 already asks for a changed file.
- Where a deletion was recorded, the name is not followed: any entry there is a file back, a
  dangling symbolic link included.
- The bytes are staged in a private directory beside the file (ENC-EX-3), which must be empty
  when opened. The staged file's inherited ACL is cleared, and when the save replaces a file, that
  file's ACL is set on it before any byte is written (hardening K10, N4). It is then swapped in with `renameatx_np(RENAME_SWAP)`. The entry the swap took out must
  be the bound file; if it is not, the swap is undone at once, the racer's file is back at the path
  untouched, and the save fails as above. The undo exchanges whatever is at the name by then, so
  it counts as done only when the save's own file comes back; otherwise the file it took out stays
  in the staging directory, which is kept, and the error names that path so the user can recover
  it; the path then holds another file, so the question above is asked too, inside the save's
  gate, and the error is reported (hardening K8, H-14). Cleanup removes an entry from the staging
  directory only when it is the one the save expects there (its own file, or the bound original
  after a verified swap). A new file (or a kept deletion) goes in with `RENAME_EXCL`, so an entry
  that appeared is a change.
- A kept deletion is recreated owner-only: the owner's bits of the mode the file had when the
  buffer last read or wrote it (`mode & 0o700`, taken from the same descriptor `fstat` as its
  identity), the folder's group, and no ACL. The moved file's current mode and ACL cannot be read,
  so nothing remembered may widen access: renaming a file away is no permission to read its next
  version, even if its mode was narrowed after loading or an ACL entry denied a reader (hardening
  K9, gate findings G1 and G2; replaces K8's N6 rule of restoring the remembered bits and group).
  Only a genuinely new file gets `0666 & ~umask`.
- Save As and Save a Copy As bind the destination the moment the panel returns (Tessera: M1's
  new-path callback in `documents::register`, where `claim_save_as` runs; plan ticket 7): the file the path
  names then (a link there is followed, as Save follows one), its resolved name and its real
  folder, or no file in that folder. Only "no such file" at the name reads as no file: a destination that cannot be
  looked up (a folder that cannot be searched, a link that leads nowhere) is refused and reported,
  never left unchecked. A folder or file swapped in after the approval is refused by the same
  writer and reported as a failed save; nothing new is asked.
- The settings door (M4, owner decision 2026-11-17: one settings door; links are refused).
  Every read, write, seed, listing and folder creation in Tessera's settings folder goes through
  `safe_save::settings::Root`, so M5's `shortcuts.xml` writer uses it too:
  - `Root::open(path)` walks down from `/` one name at a time, each opened
    `O_DIRECTORY | O_NOFOLLOW_ANY`, and makes a missing one with `mkdirat` in its parent's
    descriptor. A link anywhere on the path is refused. The descriptor is kept for the app's
    lifetime and every later operation is relative to it, so the folder is never resolved by
    path again: a folder above it, or the folder itself, swapped for a link later changes
    nothing the door does.
  - Inside it, a path is plain names (no `..`, `.`, nothing absolute) opened `O_NOFOLLOW_ANY`.
    A link anywhere on the way is refused (`Error::Link`).
  - `read(rel, limit)` opens `O_RDONLY | O_NONBLOCK`, so a FIFO never waits for a writer. The
    descriptor's `fstat` decides: anything but a regular file is refused, and so is one with more
    than one name (a hard link may be a file outside). At most `limit + 1` bytes are read, and
    more than `limit` is refused.
  - `list(rel)` lists through `fdopendir` and judges each entry with `fstatat(AT_SYMLINK_NOFOLLOW)`.
    It keeps regular files with one name and names the links it skipped, so the caller can report
    them.
  - `write(rel, bytes)` creates `.tessera-<uuid>.tmp` in the target's folder with
    `O_CREAT | O_EXCL | O_NOFOLLOW_ANY` and mode `0600`, so the bytes are owner-only while
    staged. It writes and fsyncs them, then checks the name with `fstatat(AT_SYMLINK_NOFOLLOW)`.
    A link, a folder or a FIFO there is refused. A regular file gives the new one its permission
    bits and its explicit ACL (`acl_get_fd_np` on the file's own descriptor, opened without
    following, then `acl_set_fd_np`). A new name gets the mode a plain create gives (`0666`
    less the umask), read from an empty probe file because reading `umask` means setting it,
    which races other threads (`a_write_stages_owner_only_and_keeps_the_mode_and_acl`). Then
    `renameatx_np(..., 0)` replaces the entry, never following it: a link or FIFO raced in after
    the check is replaced as an entry, and a link's target is left untouched. The staged name
    must still be the door's own file just before the rename, and the name must hold it just
    after; an entry another program swapped in for the staged file is `Error::Replaced`, never
    reported written. The temporary name ends in `.tmp`, so a crash leftover is never listed as
    a theme or a UDL, and it is removed on every failure.
  - `seed(rel, bytes)` is the same, staged `0600` and given the create mode, with
    `RENAME_EXCL`: an entry that is there, or appears in
    between, is kept (`Seeded::Kept`). A volume without the exclusive rename refuses the seed.
    `seed_executable(rel, bytes)` adds execute to the create mode wherever it reads, for an
    imported plugin's programs (10-plugins.md, PLUG-DIR-1).
  - `create_dir(rel)` is `mkdirat` in its folder's descriptor, and says whether the folder was
    missing. UDL seeding goes ahead only when it was.
  - Snapshots and `session.xml` (`crate::lifecycle`) use the door too. `write_private` and
    `seed_private` stage the file in a private staging folder of their own in the destination's
    folder (`.tessera-<uuid>.tmp`, `mkdirat` `0700`, then `0700` and an empty ACL on its
    descriptor before anything is created in it, `acl_init(0)`, `acl_set_fd_np`), set the staged
    file to `0600` with an empty ACL before its first byte, and rename it out into place; the
    staging folder is then removed. An ACL the folder above passes down therefore never reaches
    the staged file, and no other user can open it at any point, not even in the moment between
    its create and the ACL being cleared (final review 3, T3). `open_private_dir` makes a
    missing folder the same way: made in a staging folder, set to `0700` with an empty ACL there,
    renamed in with `RENAME_EXCL`. No umask, earlier mode or inherited ACL entry lets anyone else
    read a payload, `backup/` or `session.xml` and its backup, all written private
    (`snapshots_and_the_session_drop_inherited_acls`,
    `private_folders_and_files_drop_inherited_acls`). `open_private_dir(rel)` then opens the
    folder once without following, sets it to `0700` with an empty ACL through that descriptor,
    and returns a door of its own over it: the snapshot code opens
    `backup` once a run and does every payload write, removal and listing through that held
    descriptor, so a folder put at `backup` mid-run receives nothing
    (`a_backup_folder_swapped_mid_run_receives_nothing`).
    `remove(rel)` unlinks a file or a link as an entry, never its target, and refuses a folder.
    `rename(from, to)` moves a regular file inside the folder (SES-EX-2's quarantine) and refuses
    a link at `from`. A linked `backup` or `session.xml` is refused, and the snapshot fails, so
    quit asks instead (`private_files_removal_and_rename_never_follow_a_link`,
    `a_linked_backup_or_session_is_never_written_through`,
    `sessions_and_snapshots_reach_disk_only_through_the_door`).
  - `holds(rel, source)` tells whether the entry, not followed and with one name, is the very
    file an import read. A hard-linked destination is no shortcut, as reads refuse one: the
    import copies the bytes in under a name of its own.
  - `read_source(path, limit)` reads an import's source. The picked path is resolved once with
    `realpath`, links on it followed, and that file is the user's choice: macOS's `/tmp` and
    `/var` are links, and user folders behind links are common, so refusing them would break
    ordinary picks. A resolved path in the settings folder is read through the door as `read`
    reads it. One outside is opened `O_NOFOLLOW_ANY | O_NONBLOCK` and judged by its descriptor's
    `fstat`, so a link swapped in after the pick was resolved is refused, never followed
    (`a_picked_source_is_resolved_once`, `an_import_reads_its_source_without_links`).
  - Tests: the checker `the_settings_door_holds_under_every_interleaving`,
    `the_door_refuses_links_and_names`, `a_write_stages_owner_only_and_keeps_the_mode_and_acl` and
    `a_picked_source_is_resolved_once`
    (safe_save `settings_checker.rs`). Six scenarios run in a fresh folder per ordering: seed,
    write, read, list then read, import from outside, and import from inside. Each runs once
    before the root is opened and before each of the door's steps (open, staged, check, rename).
    In each ordering another program does one thing:
    - swaps the root, its parent or the target's folder for a link to a mirror outside;
    - swaps the target for a link, a FIFO, a folder or a hard link to an outside file;
    - creates or deletes the target;
    - moves the staged file out of the folder, or replaces it with a link;
    - swaps an import's source for a link, a hard link to an outside file or a FIFO, or deletes
      it.

    The oracle:
    - the outside tree gains no entry and changes no byte. A raced link or FIFO at the target is
      judged this way: the link's target is untouched and nothing outside changed;
    - no read returns outside bytes, no import from inside copies them in, and nothing blocks;
    - a listing names only the original folder's entries, and not the target as a file when it
      was a link, FIFO, folder or hard link as the listing looked;
    - a seed keeps an entry put there before its rename, inode and bytes, and a seed that
      reports writing left exactly its bytes;
    - a reported write left a regular file with its bytes in the original folder.

    451 orderings run in about 12 s on an idle machine. The 11 that move the staged file out
    are counted as the stated limit below; their only allowed change outside is that moved
    file.
  - Limits. These are recorded, not fixed:
    - A folder of the settings folder moved out of it by another program, after the door opened
      it for one operation, still receives that operation's bytes. It is the original folder,
      wherever it now is.
    - A process of the same user that moves the staged file out of the folder while it is being
      written takes the bytes written to it there, outside the folder. The rename then finds no
      staged file and the write fails, but those bytes are where that process put them.
    - A process of the same user that unlinks a hard link's in-folder name between the read's
      `openat` and its `fstat` leaves the file with one name, outside. The one-name check then
      passes and the read returns that file's bytes.
    - Settings files hard-linked on purpose are refused on read, and a write replaces the shared
      entry with a file of its own.
- Limits. What remains for a local user who controls the folder and races the save:
  - On a volume without `renameatx_np`'s swap and exclusive rename (it answers ENOTSUP: FAT,
    ExFAT, some network volumes), the name is checked once more through the folder's descriptor,
    then `renameat` replaces it. An entry swapped in between those two calls is replaced.
  - A volume that ignores ownership (`MNT_IGNORE_OWNERSHIP`, Finder's "Ignore ownership on this
    volume") treats every user as the owner of every file, so the staging directory keeps nobody
    out. Such a volume saves the same way, through the checked `renameat`, with the same window;
    and while the bytes are staged another user can read or rewrite them, which the save does not
    detect. macOS enforces ACLs there, so K10 puts the original's ACL on the staged file before its
    bytes; but every user counts as the owner and may be able to rewrite an ACL, and the staged
    file has no ACL between its creation and K10's step. A user the ACL denies can still put a file
    of their own in place of the staged one. A kept deletion there has no ACL to copy, so its
    recreated file keeps out no one. Whether a second user can rewrite such an ACL is not
    established (gate records N4, N4-K, N4-S, 0.2.1).
  - A write in place keeps the original file identity. With MAC-SAVE-2 enabled, a change in
    modification time requires Overwrite approval, and the writer rechecks the approved time
    when publishing. That check compares the filesystem's reported time at its available
    precision.
  - Bytes restored from a snapshot payload are bound to whatever the path names at restore, which
    is not necessarily the file they were taken from.
  - The staging directory is removed by name after checking that the name is still its directory;
    a racer who swaps an empty directory of the user's in between those two calls gets that empty
    directory removed instead. An empty directory of the user's swapped in for the staging
    directory right after it is created is used as the staging directory and removed the same way.
    Only empty directories are at stake.
  - A racer running as the same user can do anything the user can, the staging directory included;
    the staging directory's protection is against other users.
  - By design, a kept deletion does not get back the group or other access, ACL grants,
    extended attributes or flags of the file it replaces; the user widens them again if wanted.
    (K9; not part of the acceptance below.)
  - The name a save binds after creating a file (a kept deletion, Save As onto no file) is the one
    it gave; a volume that stores names in another normalization (HFS+) answers the next
    resolution with the stored bytes, so the first Save after that may ask VIEW-EXT-1's question
    once, spuriously. (Added by K8 with the byte comparison; not part of the acceptance below.)
  - These limits were accepted as residual risk for 0.2.0 by the owner on 2026-11-11, after the
    final review of `49d0c25`
    (`.scratch/security-gate/2026-11-11-hardening/codex-k72-review-49d0c25.md`).
- Tests: `crates/safe_save/src/tests.rs` and the binding tests in `crates/tessera/src/fs.rs`; the
  Save As routes through the prompt gate come with plan tickets 5–7.

## Large-file mode (VIEW-LARGE-1)

`<GUIConfig name="largeFileRestriction">` (`Parameters.cpp:6921-6934`; defaults
`Parameters.h:703-716`: 200 MiB, on, every `allow…` off, `deactivateWordWrap` on). The rules are
`npp_core/src/large_file.rs`; the flag and its effects are `documents/large_file.rs`.

- A file of `fileSizeMB` MiB or more (1-4096, else 200) is large when `isEnabled`
  (`Buffer.cpp:981-983`). The flag is set when the file is read.
- A large document is not styled (`SC_DOCUMENTOPTION_STYLES_NONE`, `Buffer.cpp:997`): Tessera's
  Lexilla painter skips it (`highlight.rs`). Its language is still set from the name.
- Its language is never detected from the content, which looks at the size alone, the
  restriction on or off (`Buffer.cpp:2274-2275`).
- With `deactivateWordWrap`, word wrap is off in the editors that show it (`Buffer.cpp:986-993`).
  Notepad++ toggles View › Word wrap for the whole view; Tessera's wrap is per editor, so only
  the large document's editors lose it.
- No snapshot is taken of it (`FileManager::backupCurrentBuffer`, `Buffer.cpp:1290`), and no
  backup on save (FILE-BACKUP-1).
- The gates `allowBraceMatch`, `allowAutoCompletion`, `allowSmartHilite` and `allowClickableLink`
  (`Buffer.cpp:796-819`) are `Documents::allow_brace_match`, `allow_auto_completion`,
  `allow_smart_hilite` and `allow_clickable_link`: open for a document that is not large, when
  allowed, or with the restriction off. Their callers: brace matching (`Notepad_plus.cpp:3222`,
  `matching::refresh`), auto-insert and typing completion (`NppNotification.cpp:213`,
  `autocomplete.rs`: `auto_insert`, `char_added`, `is_completion_trigger`; the Auto-Completion
  commands are not gated, as in Notepad++), smart highlighting (`:458`, `:477`,
  `smart_highlight::refresh`) and clickable links (`Notepad_plus.cpp:3722`, `links.rs`: the
  underline and the double click). Tests `a_large_document_lights_no_brace`,
  `a_large_document_completes_nothing_while_typing`, `a_large_document_lights_no_occurrence`,
  `a_large_document_has_no_clickable_link`.
- A file whose load buffer passes `INT_MAX` (`size + min(1 MiB, size / 6)`,
  `Buffer.cpp:2044-2084`) asks `WantToOpenHugeFile` first, unless `suppress2GBWarning`. Tessera's
  load door refuses the read before any byte is read and asks; Yes opens the file again. The
  refused open leaves no tab: Zed's "could not open" item for it is taken away, so only the
  question shows (`a_2gb_file_asks_first`).

Tests: `reads_every_field`, `flag_and_gates`, `the_2gb_question` (npp_core);
`a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`,
`a_large_document_takes_no_snapshot`.

## Backup on save (FILE-BACKUP-1)

`<GUIConfig name="Backup">` `action`, `useCustumDir` and `dir` (`Parameters.cpp:6751-6762`) and
`Notepad_plus::fileSave` (`NppIO.cpp:1794-1877`). The names are `npp_core/src/backup.rs`; the copy
is Tessera's writer (`fs.rs`, `Door::backup`).

- A Save of a document's own file (never Save As, never a snapshot) first copies the file it
  replaces, unless the document is in large-file mode (`NppIO.cpp:1797`).
- `action` 1 (simple) names the copy `<name>.bak` in the file's folder; 2 (verbose) names it
  `<name>.<%Y-%m-%d_%H%M%S>.bak` in `nppBackup` under the file's folder, local time. With
  `useCustumDir` and a `dir` that is not empty, the copy goes in `dir` instead, `%NAME%` expanded
  from the environment (`ExpandEnvironmentStrings`). A missing folder is made, owner-only.
- The copy is document bytes: the file is read bound and written with `safe_save`, under the save
  lock, and a file open in Tessera is never the target. The copy takes the source's extended
  ACL, mode and group, never the umask's or an older copy's: it is staged owner-only, gets the
  source's ACL before any byte, then that mode (`safe_save::write_atomically_with_backup`). Tessera's addition:
  another local user never reads a private file through its copy, a deny entry included.
- A copy that cannot be made asks `FileBackupFailed`; No saves nothing, and Zed then reports the
  save as failed, where Notepad++ says nothing more. Yes saves.
- Deviation: with no file at the path (a deleted file kept in the editor), there is no previous
  version, so nothing is copied and nothing is asked; Notepad++'s `CopyFileEx` fails and asks.

Tests: `reads_the_three_fields`, `names_and_folders`, `expands_known_names_only` (npp_core);
`a_save_backs_up_the_file_it_replaces`, `a_backup_carries_the_source_permissions`,
`a_failed_backup_asks_before_saving`; `a_copy_carries_its_sources_acl` (safe_save).

## Rename (VIEW-RENAME-1)

File › Rename (`IDM_FILE_RENAME`, `NppCommands.cpp:395`; `Notepad_plus::fileRename`,
`NppIO.cpp:2097-2210`):

- A document whose file exists on disk (`NppIO.cpp:2111-2133`): a save panel picks the new name,
  and the file moves there (`FileManager::moveFile`, `Buffer.cpp:1212-1237`). The document keeps
  its text, undo and unsaved state, and takes the new path.
- An untitled document (`NppIO.cpp:2134-2186`): the Rename Current Tab dialog names its tab. The
  name is trimmed. An unchanged name does nothing. An empty name is refused with
  `The specified name cannot be empty, or it cannot contain only space(s) or TAB(s).`, and a name
  another tab shows, in either view, with `The specified name is already in use on another tab.`,
  both titled `Rename failed`.
- **VIEW-RENAME-2.** *useContentAsTabName* (`NewDocDefaultSettings useContentAsTabName`;
  `NppNotification.cpp:55-64`, `useFirstLineAsTabName`, `NppIO.cpp:2213-2262`): an edit of an
  untitled document names its tabs from its first line, normalized as `Buffer::normalizeTabName`
  does (`Buffer.cpp:365-400`: spaces trimmed, `\\/:*?"<>|`, tab, CR and LF removed, cut to 63
  UTF-16 units; `npp_core::doc::content_tab_name`). An empty name, the name it has, or a name
  another untitled tab shows (without case, `findBufferByName`) leaves the tab as it is; a tab
  File › Rename named keeps its name. Deviation: Notepad++ runs it on edits of line 0 only;
  Tessera on every edit, with the same result. Tests
  `an_untitled_tab_takes_its_first_line_as_its_name`, `content_tab_names_are_normalized`.

Tessera: the move goes through the door (`crate::fs::rename`, `Door::rename`), under the save lock,
with `safe_save::rename_bound`. The new name's folder is opened by descriptor in the turn the save
panel returns (`safe_save::RenameTarget`), and the file moves into that folder only: a folder or a
link put at its path since refuses the rename (`its folder was replaced on disk after it was
chosen`). The old name's folder is opened by descriptor too, and the entry checked to be
the very file the document is bound to. It renames with `renameatx_np` `RENAME_EXCL`, then checks
the entry that arrived. The document is rebound to the file at its new name before the lock is let
go, as its own Save rebinds it. A load, Save As or reload in flight on the file, or any claim on the
new name, refuses the rename. Every other window's document on the same file follows by identity
(`Documents::file_changed`). Its Save then writes to the new name.

Deviation: Notepad++'s save panel asks before replacing a file, and `MoveFileEx` then replaces it
(`MOVEFILE_REPLACE_EXISTING`). Tessera never replaces an existing name. It refuses with
`Rename failed` and the reason `“<path>” already exists.`. Notepad++'s elevated retry
(`#UAC-MOVEFILE#`) has no macOS counterpart. Tests: `rename_moves_a_saved_file_and_the_document_follows`,
`rename_onto_an_existing_name_is_refused`, `rename_moves_the_same_file_in_another_window`,
`rename_names_an_untitled_tab`, `rename_moves_only_into_the_folder_its_panel_picked`, and
safe_save's `rename_bound_*`.

## Load and Save Session (VIEW-SESSION-1)

- **Save Session...** (`IDM_FILE_SAVESESSION`, `NppCommands.cpp:461`; `fileSaveSession`,
  `NppIO.cpp:2921-2995`): a save panel picks the file. The current session
  (`getCurrentOpenedFiles`, `Notepad_plus.cpp:6588-6666`) is written there in session.xml's format
  ([02-formats/session.md](02-formats/session.md)). Each file's `startPos` and `endPos` are the
  anchor and the caret as Scintilla's byte offsets, every CR counted. `lang` is the Language
  menu's text (LANG-SESSION-1).
- **Load Session...** (`IDM_FILE_LOADSESSION`, `NppCommands.cpp:457`; `fileLoadSession`,
  `NppIO.cpp:2852-2918`, then `loadSession` with snapshot mode off, `NppIO.cpp:2494-2850`): an
  open panel picks one file. Every listed file that exists opens in this window, with its
  language, code page (`encoding`, through Encoding › Character sets) and selection. A missing
  file is left out, or kept as a placeholder (VIEW-LAUNCH-2).

Tessera: Save Session writes through the door (`crate::fs::write_chosen`), with safe_save and the
destination bound in the turn its panel returns. A file any document claims is refused, so a
session never lands on an open document. Both directions also carry, as Notepad++ does:

- `firstVisibleLine`, the document line at the top (`SCI_DOCLINEFROMVISIBLE`,
  `ScintillaEditView.cpp:2210-2218`; restored by `restoreCurrentPosPreStep`, `:2244-2250`), Zed's
  scroll row converted through its folds;
- bookmarks (`<Mark>`; `SCI_MARKERNEXT`, `Notepad_plus.cpp:6645-6652`; `SCI_MARKERADD`,
  `NppIO.cpp:2632-2635`), Zed's bookmark store;
- folds (`<Fold>`, the folded header lines; `Notepad_plus.cpp:6654-6661`, `setHeaderLineState`,
  `NppIO.cpp:2594-2602`), Zed's crease on each line;
- a UDL's name in `lang` (`NppIO.cpp:2565-2620`);
- `tabColourId`, each tab's colour in its view (`getIndividualTabColourId`,
  `Notepad_plus.cpp:6642`; `setIndividualTabColour`, `NppIO.cpp:2623`, `:2763`), -1 or out of
  range for none (06-commands.md VIEW-TABCOL-1);
- the sub view: its files open in the window's second pane, split off the first when needed, and
  a file also in the main view is cloned there (`NppIO.cpp:2660-2795`); each view's active tab and
  the active view come back (`:2797-2817`).

Zed cannot express, so neither direction carries them: `xOffset` and `scrollWidth` (pixels;
Tessera keeps Zed's horizontal scroll), `wrapCount`, `selMode` (Zed keeps no column-selection
mode), the `map*` Document Map position, `RTL`, `tabPinned` and `userReadOnly`.
A bookmark of an untitled document is not kept, since Zed keeps bookmarks of files only.
Notepad++'s multi-instance setting, which can load a session in a new instance
(`NppIO.cpp:2890-2900`), is VIEW-MOVE-1's. Tests: `save_session_writes_the_open_files`,
`load_session_opens_the_listed_files`, `session_carries_view_state`,
`load_session_restores_view_state`.

## New instance (VIEW-INST-1)

View › Move/Clone Current Document › Move to New Instance and Open in New Instance
(`IDM_VIEW_GOTO_NEW_INSTANCE`, `IDM_VIEW_LOAD_IN_NEW_INSTANCE`, `NppCommands.cpp:3555-3561`;
`docOpenInNewInstance`, `Notepad_plus.cpp:5121-5175`):

- An untitled or unsaved document does nothing (`:5125-5126`).
- Otherwise a second instance starts on the file with `-multiInst -nosession`, `-l<lang>` unless
  the language is a UDL's, and the caret's 1-based `-n<line>` and `-c<column>` (`:5130-5166`).
  Move then closes the document here, and the window when it was the last (`:5170-5174`).

Tessera starts the instance the macOS way: `open -n <bundle> --args …` inside the app bundle, the
same executable otherwise. Tessera reads Notepad++'s options at launch (`npp_core::command_line`;
`-multiInst`, `-nosession`, `-n`, `-c`, `-l`), so none is opened as a file, and applies `-n`, `-c`
and `-l` to the file once it has opened (CLI-APP-1). `-c` is a display column both ways, a tab
counted to its stop (`SCI_GETCOLUMN` sent, `SCI_FINDCOLUMN` read). Deviation: Move keeps the
document open, as Open does, because no instance can yet confirm that it opened the file. Closing
it first could lose it if the launch failed. The confirmation is to come over M9's CLI socket.
Tests: `a_new_instance_starts_on_the_document`,
`an_unsaved_document_starts_nothing`, npp_core's `command_line` tests.

## Multi-instance setting (VIEW-INST-2)

Preferences › Multi-Instance & Date's choice, `<GUIConfig name="multiInst" setting>` (0
mono-instance, 1 "Open session in a new instance", 2 "Always in multi-instance mode";
`Parameters.cpp:6948-6951`, `MISC/Common/NppConstants.h:214-219`):

- 2 makes every launch an instance of its own (`winmain.cpp:841-849`): it never hands its files
  to the running instance (`:871`), and only the first instance remembers the session.
- 1 and 2: Load Session, and opening a session file (`doOpen`, `NppIO.cpp:332-336`), start a new
  instance with `-multiInst -nosession -openSession <file>` unless this instance is empty, one
  clean untitled tab per view (`fileLoadSession`, `NppIO.cpp:2880-2901`). Under 1 a session
  loaded into an empty instance is also written back at exit (`:2912-2913`,
  `NppBigSwitch.cpp:3046-3048`).

Tessera is one process, and a window stands for an instance, as Open in New Instance's `-multiInst`
makes a window when the CLI hands it on (MAC-CLI-1). So under 2 a Finder open (`main.rs`'s
`open_in_front_window`) and a command-line open (`cli_server.rs`) make a new window, and that
open does not change the running app's `-nosession`; a session file named that way loads in a
new window. Under 1 and 2 Load Session and opening a session file load it in a new window when
this one is not empty (`commands::file::load_session_in_new_window`). Deviations: the one process
writes one `session.xml` from every window, where Notepad++'s later instances write none, and the
write-back of a session loaded into an empty instance under 1 is not done. Tests:
`commands::instance::tests::a_finder_open_makes_a_window_when_always_multi_instance`,
`commands::file::tests::load_session_opens_a_new_window_under_multi_instance`, npp_core's
`the_setting_decides_where_launches_and_sessions_open`.

## Window position (VIEW-POS-1)

`<GUIConfig name="AppPosition" x y width height isMaximized>` (`Parameters.cpp:6441-6470`, an
all-or-nothing group for the four numbers; written at `:7775-7784`; defaults `0 0 1024 700`,
`Parameters.h:751`):

- The main window opens at that frame, maximized when `isMaximized="yes"`
  (`Notepad_plus_Window.cpp:135-153`, `:201`).
- Notepad++ checks no screen itself. It hands the frame to `SetWindowPlacement`, which "will take
  care of situations, where saved position was in no longer available monitor" (`:152`). Windows
  moves a frame only when it would be completely off the screen, onto the nearest monitor.
- At exit `saveGUIParams` takes the window's normal frame (`GetWindowPlacement`'s
  `rcNormalPosition`, kept while maximized) and whether it is maximized
  (`Notepad_plus.cpp:995-1003`).
- `-x` and `-y` beat it: with both given the window is moved there at AppPosition's size
  (`::MoveWindow`, `Notepad_plus_Window.cpp:129-131`) and shown normal, not maximized
  (`SW_SHOW`, `:198-199`), so the exit write takes that frame with `isMaximized="no"` unless the
  user moved or maximized it since.

Tessera (`app_position.rs`, `npp_core::app_position`): before the first window opens,
AppPosition becomes the bounds Zed opens a window at when it has none of its own (Zed's
`default_window_bounds` record), so only the first window takes it, as only Notepad++'s main
window does; later windows keep Zed's rule, the last bounds a window had. A frame overlapping
no part of the primary display's visible area moves into it, cut to its size. The exit write
takes the front window's normal frame and whether it is maximized or full screen, as the window
last stood, also after it closed. A zoomed window's normal frame is its own last unzoomed frame,
or, for a window that opened zoomed, the frame it opened at, also in full screen entered from
zoomed: Zed reports a zoomed window windowed at the screen's frame, takes that frame as full
screen's restore frame (`window_will_enter_fullscreen`) and keeps no normal frame (`gpui_macos`
`window.rs`), so Tessera keeps each window's own (finding APPPOS-ZOOM, `docs/formal/FINDINGS-rpc.md`;
`app_position::tests::a_zoomed_window_records_its_own_normal_frame`). With `-x` and `-y` the first window opens at that point with
AppPosition's size, windowed, its place unchecked against the screens as `MoveWindow` checks none
(`app_position::tests::x_and_y_beat_app_position_and_quit_writes_them`). Adaptations: the numbers are macOS points from the top left of
the window's display, not Windows virtual-screen pixels, and the window opens on the primary
display, since AppPosition names no display. The frame is the whole window, as
`rcNormalPosition` is (`Notepad_plus_Window.cpp:147-153`, `Notepad_plus.cpp:999-1002`), with
macOS's title bar standing for Windows' non-client area: GPUI opens a window at its content
(`initWithContentRect:`), so Tessera opens it that title bar shorter (`+[NSWindow
frameRectForContentRect:styleMask:]` for the window's style, 32 points on macOS 27) and the
exit write adds the title bar to the content, so a window left as it opened writes AppPosition's
own numbers back
(`app_position::tests::the_first_window_opens_at_app_position_and_quit_writes_it`).
Each number is any `int` `std::stoi` takes, and Notepad++ adds them unchecked
(`Notepad_plus_Window.cpp:146-147`); Tessera neither panics nor wraps at the ends of the range.
A negative width or height reads as 0, and a size larger than the box around the screens is cut
to it, in both paths, `-x`/`-y` included, as Windows limits a window to its largest tracking size,
the virtual screen's (`WM_GETMINMAXINFO`, `ptMaxTrackSize`).
Tests: `app_position::tests::the_first_window_opens_at_app_position_and_quit_writes_it`,
`points_saturate_at_the_int_range`, npp_core's `app_position_is_read_and_written`,
`a_frame_off_every_screen_moves_to_the_nearest`, `extreme_values_neither_panic_nor_wrap`.

## Document switcher (VIEW-SWITCH-1)

Switch to Next Document and Switch to Previous Document, Ctrl+Tab and Ctrl+Shift+Tab
(`IDC_NEXT_DOC`, `IDC_PREV_DOC`, `Parameters.cpp:356-357`; `NppCommands.cpp:4037-4068`), do
nothing with one tab in the visible views. Preferences' "Enable document switcher" (`TaskList`)
and "Enable MRU behaviour" (`MRU`, both on by default, `Parameters.cpp:6301-6308`) decide:

- `TaskList` off: `activateNextDoc` (`Notepad_plus.cpp:4397-4422`) activates the current view's
  next or previous tab; past its end the other view's first tab when that view is visible, before
  its start the other view's last, otherwise it wraps in the view.
- `TaskList` on: the document switcher (`TaskListDlg`) lists the current view's tabs, then the
  other view's (`getTaskListInfo`, `Notepad_plus.cpp:6018-6042`). With `MRU` they are sorted by
  last use, most recent first, and the current row is the first; without it the current row is
  the active tab (`NppBigSwitch.cpp:1322-1362`). The list opens one row past the current one, or
  before it for Ctrl+Shift+Tab, wrapping (`TaskListDlg.cpp:82-88`). While Ctrl is held, Tab and
  Shift+Tab move the selection (`TaskList.cpp:279-289`); releasing Ctrl activates the selected row
  (`:239-244`, `TaskListDlg.cpp:194-201`), as a click does; Escape dismisses it.
- `MRU` also decides which tab a close activates (CLOSE rule 5).

Tessera (`commands/switcher.rs`, `npp_core::doc_switch`): the chord is ⌃Tab, since ⌘Tab is the
app switcher (CMD-MAC-2). The current view is the active pane, the other views the window's other
panes; last use is Zed's pane activation history, one counter for every pane. The switcher is a
modal list of full paths (the untitled tab's name otherwise) with `*` on unsaved ones; releasing
⌃ and ⌘ picks, ↑ and ↓ move, Return picks, and the window losing focus dismisses it, as
Notepad++ dismisses it on activation. Zed's own `tab_switcher` was not used: it is a fuzzy picker
in last-use order only, one pane or all panes merged by path, with no tab-order mode. `MRU` sets
Zed's `tabs.activate_on_close` (`history`, or `neighbour` when off). Tests:
`commands::switcher::tests::the_task_list_opens_in_mru_order_and_picks`,
`without_the_task_list_ctrl_tab_goes_to_the_next_tab`, `preferences::tests::mru_chooses_the_tab_a_close_activates`,
npp_core's `next_doc_crosses_into_the_other_view`, `the_switcher_lists_both_views_in_tab_or_mru_order`.

## Synchronized views (VIEW-SYNC-1)

View › Synchronize Vertical Scrolling and Synchronize Horizontal Scrolling (`IDM_VIEW_SYNSCROLLV`,
`IDM_VIEW_SYNSCROLLH`, `NppCommands.cpp:2792-2828`) and View › Zoom › Synchronize Across Views
(`IDM_VIEW_ZOOM_SYNC`, `:2781-2790`), between the main view and the sub view:

- Each is a check that flips. Turning a scroll sync on records the main view's first visible line
  minus the sub view's (`SCI_GETFIRSTVISIBLELINE`), or the same for columns, the x offset over the
  width of "P" (`SyncInfo`, `Notepad_plus.h:406-415`).
- While on, a scroll of either view scrolls the other so the difference stays (`doSynScroll`,
  `Notepad_plus.cpp:6494-6560`, on every `SCN_UPDATEUI`, `NppNotification.cpp:591`).
- All three need both views; when one goes, both scroll syncs turn off and the items are
  disabled (`checkSyncState`, `Notepad_plus.cpp:2849-2867`).
- Synchronize Across Views is kept in `config.xml` (`ScintillaPrimaryView zoomSync`); on, a zoom
  in either view applies to both.

Tessera (`commands/sync.rs`): the main view is a window's first pane, the sub view its second.
Lines are Zed's scroll position in display rows, as Scintilla's visible lines; columns are Zed's
horizontal scroll in em widths. Deviation: Zed's buffer font size is one setting for every editor,
so the views always share their zoom, and Synchronize Across Views off does not let them differ.
Tests: `vertical_sync_keeps_the_line_offset`, `horizontal_sync_keeps_the_column_offset`,
`sync_needs_two_views`, `zoom_sync_flips_and_is_kept`.

## Monitoring (VIEW-MON-1)

View › Monitoring (tail -f) (`IDM_VIEW_MONITORING`, `NppCommands.cpp:2908-2945`):

- On a monitored document it stops the monitoring.
- Otherwise the file must exist (`The file should exist to be monitored.`) and the document be
  saved (`The document is dirty. Please save the modification before monitoring it.`), each
  refusal titled `Monitoring problem` (`:2916-2944`).
- Monitoring checks the item and sets the user read-only flag
  (`monitoringStartOrStopAndUpdateUI`, `Notepad_plus.cpp:9218-9231`). A thread watches the file
  (`monitorFileOnChange`, `NppIO.cpp:66-158`): a write reloads the document at most every 250 ms
  and puts each view of it at its end (`NPPM_INTERNAL_RELOADSCROLLTOEND`,
  `NppBigSwitch.cpp:2505-2510`; `DOC_NEEDRELOAD`, `Notepad_plus.cpp:6882-6903`). The external
  change check skips a monitored document (`Buffer.cpp:432-436`).
- A deleted or renamed file stops the monitoring (`NppIO.cpp:129-133`), and so does closing the
  document (`NppIO.cpp:912-916`).

Tessera (`commands/monitoring.rs`): the read-only flag is Zed's `Capability::Read`, the one Edit ›
Read-Only sets. Every 250 ms Tessera compares the file's modification time and size, as
`CReadFileChanges` does on its timeout, and a change reloads through File › Reload's path
(`Editor::reload`, the document door's bound read); nothing is written. Deviations: no folder
notification is used, so a change shows within 250 ms rather than at once; Edit › Read-Only stays
enabled while monitoring (Notepad++ disables it, `Notepad_plus.cpp:2776`); the tab shows no
monitoring icon. Tests: `monitoring_reloads_read_only_to_end`, `a_dirty_document_is_not_monitored`,
`a_deleted_file_stops_the_monitoring`.

## Snapshots (VIEW-SNAP-1)

`FileManager::backupCurrentBuffer` (`Buffer.cpp:1287–1434`); format and payload naming in
[02-formats/session.md](02-formats/session.md).

- Only the **active** buffer is snapshotted, at three moments: the timer (every
  `snapshotBackupTiming` ms, minimum 1000, `Notepad_plus.cpp:8982–9001`), before another tab or view
  is activated, and at quit. Large files are never snapshotted.
- Dirty and changed since its last snapshot → write the payload, then clear the "changed since
  snapshot" flag. Dirty and unchanged → nothing. Clean with a payload → delete the payload.
- Tessera exception SES-EX-3 ([02-formats/session.md](02-formats/session.md)): every dirty
  document changed since its payload is snapshotted at those moments, not only the active one.
- Creating or deleting a payload path rewrites `session.xml` immediately (`Buffer.cpp:1428–1432`),
  so a crash after the first snapshot still finds it.
- An untitled buffer's payload is written to `<payload>.tmp` and then replaces the payload; a named
  file's payload is written in place (`Buffer.cpp:1354–1400`). Tessera writes both atomically.

## Quit (VIEW-QUIT-1)

`WM_CLOSE` (`NppBigSwitch.cpp:2927–3041`):

1. Snapshot mode: snapshot the active buffer.
2. Collect the session (both views, all buffers except empty untitled ones,
   `getCurrentOpenedFiles`, `Notepad_plus.cpp:6588–6666`) **before** closing anything.
3. Close all (`fileCloseAll(false, isSnapshotMode)`): in snapshot mode a dirty buffer is not
   prompted while its payload exists; if its payload is missing, ask
   `Your backup file cannot be found (deleted from outside). Save it otherwise your data will be lost. Do you want to save file "<name>"?`
   Yes / No / Cancel. Without snapshot mode every dirty buffer is prompted as in VIEW-CLOSE-1.
   Cancel aborts the quit.
4. Write `session.xml` when *Remember current session* is on and `-nosession` was not given.

Snapshot mode is `isSnapshotMode() = _isSnapshotMode && _rememberLastSession && !-nosession`
(`Parameters.h:871–873`; both settings default on in Notepad++; Tessera starts `isSnapshotMode` off,
config.md CFG-DEV-6).

Tessera: Quit and window close (`MultiWorkspace::close_window`, `workspace/src/multi_workspace.rs:555`,
reached through Tessera's quit event) run the steps above in Tessera's own sequence: snapshot every
dirty document changed since its payload (SES-EX-3), collect the session, close every tab with
VIEW-CLOSE-1's sequence, write `session.xml`, and only then call `workspace::prepare_windows_to_quit`
(`workspace/src/workspace.rs:12075`) on a workspace with nothing dirty, so Zed asks nothing. In
snapshot mode a dirty buffer goes unasked only once its payload has been read back; a payload that
cannot be read back asks the missing-payload question (`NoBackupDoSaveFile`, `NppIO.cpp:1237-1243`). Cancel stops before
anything is closed. Tessera's settings keep `session.restore_unsaved_buffers` off: Zed's own session
restore is not used.

Tessera since Wave A (`crate::lifecycle::quit`): snapshot mode is off by default (config.md
CFG-DEV-6), so quit saves untitled documents to the default folder
([MAC-QUIT-1](12-macos-integration.md#mac-quit-1--save-untitled-documents-at-quit)), collects the session (`NppBigSwitch.cpp:2955`), asks Close All's questions
over every window and closes every tab (`:2964`, fix P), and writes `session.xml` once they are
answered (`:3031`), when *Remember current session* is
on and `-nosession` was not given. In snapshot mode it snapshots, reads every payload back,
writes `session.xml` and asks nothing. An edit that lands meanwhile is not lost: once the session
is written, every document's version is checked again, a changed one is snapshotted again (up to
three rounds, then quit asks), and the app quits in the same turn as that last check
(`lifecycle::quit_then`; `an_edit_during_the_quit_is_in_its_payload`,
`edits_that_keep_landing_during_the_quit_are_asked_about`). Snapshots freeze while quit runs:
the periodic timer stops and no snapshot but quit's own registers a payload, and each round
reads back, writes and checks exactly the payloads the session it commits names; Cancel
restarts the timer (`a_timer_snapshot_during_the_quit_is_refused`,
`a_cancelled_quit_snapshots_again`). A payload that is missing or does not read back, or edits
that keep landing, send quit through the Close All sequence with `NoBackupDoSaveFile`'s question
(`fileCloseAll(false, true)`, `NppIO.cpp:1229-1254`): Yes, No and Cancel, Yes saves and a
refused save stops the quit. The session written then names no payload, so Tessera asks about
every unsaved document, where Notepad++ asks only about the ones whose backup is gone
(`quit_without_trusted_payloads_asks_no_backup_do_save_file`).
While quit closes the tabs, `_isAttemptingCloseOnQuit` holds (`commands::close::ClosingOnQuit`):
closing the last tab does not quit (`NppIO.cpp:960`; `quit_s_last_close_does_not_quit_again`), and
with *Remember current session* on the recent list is locked (`NppBigSwitch.cpp:2958-2962`); with
it off each closed file joins it (`doClose`, `NppIO.cpp:950-953`), in close order, before the list
is written (`saveLRFL`, `NppBigSwitch.cpp:3021`). The lock reads the option alone
(`getBoolChildTextNode`, `Parameters.cpp:6224`), so `-nosession` keeps it, and a window that is
not the last closes as a second Notepad++ instance exits (`-nosession`, `winmain.cpp:843-849`),
with the same lock. A file the next launch's session reopens leaves the list again (`doOpen`,
`NppIO.cpp:297`). Tests: `quit_s_closes_keep_off_the_recent_list_with_the_session`,
`quit_s_closes_join_the_recent_list_without_the_session`,
`quit_s_closes_keep_off_the_recent_list_under_nosession`,
`closing_a_window_locks_the_recent_list_only_with_the_session`. Closing the last window is Quit and runs the same sequence. Tests:
`quit_in_snapshot_mode_asks_nothing_and_keeps_every_text`,
`quit_with_a_payload_it_cannot_write_asks`, `quit_writes_the_session_only_when_remembered`,
`closing_the_last_window_runs_the_quit_sequence`.

## Launch (VIEW-LAUNCH-1)

`Notepad_plus::loadSession` (`NppIO.cpp:2494–2850`), per file in each view:

- File exists: open it; in snapshot mode with a payload path, load the payload instead and keep the
  file's path and the stored original timestamp.
- File missing but its payload exists (snapshot mode): open the payload under the stored name
  (an untitled buffer keeps `new N`).
- Otherwise: a placeholder when *KeepSessionAbsentFileEntries* is on, else the entry is dropped.
- **VIEW-LAUNCH-2.** Placeholders (`Parameters.cpp:6227`; NppIO.cpp:2499, 2550-2554, 2703-2706;
  `newPlaceholderDocument`, `Buffer.cpp:1861-1905`; `checkFileState`, 492-500): with
  *KeepSessionAbsentFileEntries* `yes`, the first missing file of a load asks once,
  `FileInaccessibleUserSession` (naming the file) for Load Session, `FileInaccessibleDefaultSessionXml`
  at launch. Yes makes each missing file of that load an empty, clean, read-only document whose tab
  is the file's name, with the entry's language; Save refuses it, and the session writes it back
  under the file's path. No drops them all. Departures: the placeholder takes no code page,
  bookmarks or position from its entry, and it stays empty when the file comes back (Notepad++'s
  file check would offer to reload it); reopening the file loads it. Test
  `missing_session_files_become_placeholders_when_kept`.
- Then restore language, encoding, user read-only, pinned, RTL, tab colour, bookmarks, folds and
  per-view position; a buffer loaded from a payload is dirty.
- **VIEW-LAUNCH-3.** A new document at launch (`Notepad_plus_Window.cpp:349-352`): with
  `NewDocDefaultSettings addNewDocumentOnStartup` and `RememberLastSession` both `yes`, a new
  untitled document (`IDM_FILE_NEW`) opens in front once the session has loaded, also when there
  was none to restore. `lifecycle::restore_at_launch`; test
  `a_new_document_opens_after_the_session_when_asked`.
- In snapshot mode the launch check (VIEW-EXT-1) compares the stored original timestamp with the
  disk: a file changed since the snapshot asks the dirty-buffer reload question, default No, so the
  restored edits stay in the editor and the disk file is untouched until the user saves.

Tessera (`lifecycle::restore_at_launch`, `open_session`): when *Remember current session* is on
and `-nosession` was not given, `session.xml` (or its readable backup, SES-READ-1) opens in the
first window after the command line's files, which stay in front. A file that exists opens with
its language, code page and selection; in snapshot mode a payload under `backup/` loads over it,
dirty, and becomes that document's payload for the next snapshot. An untitled entry with a payload
opens untitled and keeps its `new N` when no other tab holds it. Two windows on one file leave two
payloads (SES-EX-1): the first restored goes into the file's document, and each other one opens as
its own untitled, unsaved document named `<file name> (recovered N)`, so no draft goes over
another (main-session decision, 2026-11-20; Notepad++ has one window, so one document per file;
`two_drafts_of_one_file_both_come_back`). Drafts are told apart by payload, never by pane: the
first payload of a file goes into its document even when an entry before showed the file clean,
and the same payload again, by name or by bytes, is one document in both views
(`a_clean_main_view_keeps_the_sub_views_draft`). The clean, empty untitled tab a
new window starts with closes once something was restored. Deviations: a missing file with a
payload opens untitled, named after the file, where Notepad++ keeps the full path (Save then asks
where). A restored payload's document knows its file at the session's
`originalFileLastModifTimestamp`, and the launch check of every file runs once the session is in
(`snapshot_launch_asks_about_a_file_changed_since`). Tests: `launch_restores_the_last_session`,
`launch_restores_nothing_when_not_remembered`.

## Sort Lines (EDIT-SORT-1, M5)

Edit › Line Operations › Sort Lines (`NppCommands.cpp:936-1065`, sorters in
`MISC/Common/Sorters.h`, locale order in `MISC/Common/SortLocale.cpp`); pure half in
`crates/npp_core/src/sort.rs`.

- Several selections sort only as a rectangular or thin selection (`NppCommands.cpp:956-970`);
  any other set is refused. Zed keeps no block mode after a column selection
  (`Z/editor/src/editor.rs:4219-4260`), so Tessera recognises one by its shape: one selection on
  each of consecutive lines, none crossing a line end, all from one display column (a tab counts
  to its next stop, as `SCI_GETCOLUMN` does) except an empty one at the end of a line too short
  to reach it. Deviation: carets on consecutive lines at one column
  count as a thin selection and are sorted, where Notepad++ refuses carets added one by one (a
  stream multi-selection, `SC_SEL_STREAM`), because Zed's selections do not say how they were
  made. The key columns are Notepad++'s: the offsets of the rectangle's anchor and caret within
  their lines, plus their virtual space (`NppCommands.cpp:966-969`). Zed marks neither corner, so
  the anchor is the top selection's start and the caret the bottom one's end, and a corner on a
  short line gets the display columns it lacks as virtual space. So `\tb` over `    a` (tab width
  4), selected at display column 4, keys on offsets 1 to 5. Offsets count UTF-16 units (Notepad++
  uses byte offsets there, which agree for ASCII). Fixtures in `LINE_CASES`; afterwards the selections stay where the edit
  leaves them (1059).
- Keys compare as UTF-16 code units (`std::wstring`). A rectangular or thin selection sorts by the
  columns it covers: a line shorter than the first column has an empty key, and equal first and
  last columns take the rest of the line (`getSortKey`, `Sorters.h:36-60`).
- **Lexicographic** compares code units; **ignoring case** is `_wcsicmp` in the C locale (Notepad++
  never calls `setlocale`), so only `A-Z` fold, to lowercase, `_` sorts before letters, and each
  key ends at its first NUL (`c_str()`), so keys equal up to a NUL tie and keep their order
  (`Sorters.h:74-154`).
- **As integers**: digit runs compare as numbers of any length, a `-` before a digit makes them
  negative, positive beats negative, digits beat letters, and at equal value more leading zeros
  sort first (`Sorters.h:156-500`).
- **As decimals** (comma or dot): the key is cut at the first character outside
  `" \t\r\n0123456789,-"` (comma, then `,` becomes `.`) or `" \t\r\n0123456789.-"` (dot) and read by
  `_wcstod_l` in en-US; keys left with only whitespace keep their order and go first ascending,
  last descending; a key that does not parse, or sets `ERANGE` (overflow, underflow, and a
  subnormal result under UCRT: that boundary is unverified without a Windows run), stops the sort with "Unable to perform
  numeric sorting due to line N" and changes nothing (`Sorters.h:505-633`, `Common.cpp:899-932`,
  `NppCommands.cpp:1044-1055`). Tessera shows it as "Sorting Error" with the line counted from 1 in
  the document (test `a_failed_numeric_sort_names_the_line`); the integer and decimal fixtures are
  in `LINE_CASES`. After any sort of one selection, one that failed or changed nothing included,
  Notepad++ selects the whole lines (`NppCommands.cpp:1059-1065`; test
  `a_sort_reselects_whole_lines_after_an_error_or_no_change`). With no selection the document is
  one `SCI_REPLACETARGET` (`ScintillaEditView.cpp:4491`), so a caret in it ends at its start
  (test `text_commands_leave_notepad_plus_plus_s_selections`).
- **By length**, **reverse** and **randomly**: `Sorters.h:635-701`. Random keeps only the contract,
  a shuffle of the lines from one seed: Notepad++'s sequence is the C++ library's.
- **In locale order** (`SortLocale::sort`, `SortLocale.cpp:28-317`, called at
  `NppCommands.cpp:1069-1081`) picks its lines its own way, not by the rules above:
  - Several selections sort only as a block (recognised as above); each line's key is its own
    selected span, or the rest of the line when every selection is empty (163-167). Any other set
    shows the warning "Sort not performed" / "Sorting multiple selections is not supported."
    (22, 97) and changes nothing (test `a_locale_sort_of_several_selections_is_not_performed`).
  - One selection takes its lines whole with their EOLs; a selection ending at a line start does
    not take that line (99-117). No selection takes the whole document except an empty last line,
    so `b\na\n` sorts to `a\nb\n` where the other sorts give `\na\nb` (86-95).
  - Under two lines nothing is sorted and nothing is said (`sortNothing` has status 0, 21, 119).
  - A range ending in a last line without EOL gives that line one for the sort and drops the
    result's last EOL (72-80, 110-114, 214-224).
  - Keys compare as Windows `LCMapStringEx` sort keys for `LOCALE_NAME_USER_DEFAULT` with
    ignore-case and digits-as-numbers on (31-37, 200-205; defaults `SortLocale.h:34-37`), in a
    stable sort both ways (210-212). Tessera's counterpart is macOS's
    `CFStringCompareWithOptionsAndLocale` with `kCFCompareLocalized`, `kCFCompareCaseInsensitive`
    and `kCFCompareNumerically` under `CFLocaleCopyCurrent()`, the user's current locale
    (`commands/edit.rs`, `locale_order`). Windows' word sort (no `SORT_STRINGSORT`) passes over
    hyphens and apostrophes and CF does not, so keys compare first without them and whole on a
    tie: `co-op` sorts beside `coop`, after `coo`. The two tables can still disagree on other
    symbols and on ties Windows breaks; unverified until a Windows fixture exists.
  - Afterwards a selection covers the sorted lines in its direction, and a caret follows its line
    at the same offset (250-260, 304-316). Deviation: a block's selections stay where the edit
    leaves them, as for the other sorts; Notepad++ restores the rectangle with its virtual space,
    which Zed does not have. Fixtures in `LOCALE_CASES` (test `locale_sorts_follow_sortlocale_cpp`).
- Without columns Notepad++'s `std::sort` may reorder equal keys; Tessera always sorts stably,
  one of the orders `std::sort` may give.
- `IntegerSorter`'s comparison is not a total order (a lone `-` reads by what follows it, and
  non-numbers subtract code units, `Sorters.h:161-327`). Notepad++'s `std::sort` on it is
  undefined behavior (C++ [alg.sorting]/3 asks for a strict weak ordering), so the order of keys
  that compare inconsistently is implementation-defined: Tessera's is its own stable merge sort,
  which never panics where Rust's `sort_by` may (test `numeric_sorts_never_panic_on_any_lines`,
  2400 seeded cases through the integer and decimal kinds). Consistent keys sort as before.
- Tests: `integer_sort_matches`, `decimal_sorts`, `lexicographic_length_and_reverse`,
  `locale_sort`, `locale_sorts_follow_sortlocale_cpp`.

## Column Editor numbers (EDIT-COLNUM-1, M5)

Edit › Column Editor › Number to Insert (`ScintillaComponent/columnEditor.cpp:269-400`,
`ScintillaEditView::columnReplace`, `ScintillaEditView.cpp:3985-4075`); pure half in
`crates/npp_core/src/column_editor.rs`.

- Fields parse as `std::stoi` in the chosen base with the whole field consumed; empty is 0, and a
  failure (or a typed `-1`, the failure sentinel) flashes the field red (`columnEditor.cpp:750-791`).
- Each value is written `repeat` times before the increase is added; a repeat of 0 counts as 1
  (`columnEditor.cpp:295-298`). Values widen to `size_t`, so negative fields wrap.
- Every number is as wide as the wider of the first and last value (`getNbDigits`,
  `ScintillaEditView.cpp:331-342`, 4035-4037); leading zeros or spaces pad on the left, and "none"
  pads with spaces on the right (`variedFormatNumber2String`, `ScintillaEditView.h:92-191`). Hex
  is lowercase or uppercase; octal and binary have no prefix.
- Tests: `column_number_sequences`, `column_fields_parse_as_stoi`.

## Column Editor (EDIT-COLED-1, M5)

Edit › Column Editor... (`IDM_EDIT_COLUMNMODE`, `NppCommands.cpp:1934-1939`) opens the "Column /
Multi-Selection Editor" dialog (`ScintillaComponent/columnEditor.rc`, `columnEditor.cpp:198-400`),
Tessera's first modal dialog (CMD-DIALOG-1). App half in `crates/tessera/src/commands/column.rs`.

- Text to Insert, or Number to Insert with Initial number, Increase by, Repeat, Format (Dec, Hex
  with a-f or A-F, Oct, Bin) and Leading (None, Zeros, Spaces).
- **EDIT-COLED-2.** The fields open as `config.xml`'s `<ColumnEditor>` keeps them
  (`columnEditor.cpp:70-108`), else as `ColumnEditorParam`'s defaults (`Parameters.h:1201-1214`):
  Number to Insert (`_mainChoice = activeNumeric`, `NppConstants.h:164-165`), empty fields,
  decimal, no leading. A number field reopens as `setNumericFields` writes it (677-745): decimal
  unsigned, another base in its digits. However the dialog closes, its fields are kept, as
  Notepad++ stores each change as it is typed (451-540): an empty number field as none (`-1`), one
  that does not parse not at all. They reach the file with the exit write
  (`NppBigSwitch.cpp:2973`). The section is read by `feedColumnEditorParameters` and written by
  `writeColumnEditorSettings` (`Parameters.cpp:3855-3925`, `5554-5644`; chapter 02, config.md).
  Tests `the_fields_are_kept_in_config_xml`, `column_editor_reads_and_writes_its_fields`,
  `field_text_follows_set_numeric_fields`.
- A number field that does not parse keeps the dialog open with Notepad++'s balloon text
  (`Entered string "9":` and the base's digits, `sendValidationErrorMessage`,
  `columnEditor.cpp:793-821`) shown under the fields, and nothing is written (276-299).
- With several selections, each one in position order gets the next text and then covers it
  (`columnEditor.cpp:217-224`, 311-322; `columnReplace`, `ScintillaEditView.cpp:3920-4075`). Zed
  has no virtual space, so Notepad++'s virtual-space padding does not arise.
- With one selection, only its caret counts: every line from the caret's to the document's last
  (an empty last line included) gets its text at the caret's column, a shorter line padded with
  spaces to it first (229-261, 335-399). Columns count tabs to the next tab stop and any other
  character as one (`Document::GetColumn` and `FindColumn`, `scintilla/src/Document.cxx:1831-1906`;
  `column_of`, `find_column`, `caret_insertions`).
- The edit goes through the registry's `apply_view_edits` as one undoable step, and every break
  keeps its own ending (`Applied::of_edits`), as Notepad++'s `SCI_BEGINUNDOACTION` group does.
- Tests: `columns_count_as_scintilla`, `caret_mode_inserts_down_to_the_last_line`,
  `inserts_and_messages_follow_the_dialog`, `applied_moves_exceptions_past_insertions`,
  `numbers_go_down_from_the_caret_as_one_undo`, `text_replaces_every_selection`,
  `a_bad_field_keeps_the_dialog_open`.

## Split Lines (EDIT-SPLIT-1)

Edit › Line Operations › Split Lines (`NppCommands.cpp:2104-2131`); pure half in
`crates/npp_core/src/split.rs`.

- With one selection only: its whole lines are selected, anchor at the first line's start and
  caret at the last line's end (`SCI_SETSELECTION(caretPos, anchorPos)`), even from a caret and
  when nothing splits; then `SCI_LINESSPLIT` (`Editor::LinesSplit`, scintilla/src/Editor.cxx:1796)
  puts an EOL where each line wraps. The EOLs go before the caret, so it ends at the new end.
- Width with an edge (`NppCommands.cpp:2113-2129`, `npp_core::split::edge_width`): the last edge
  column plus one, in widths of "P" (`SCI_TEXTWIDTH(STYLE_DEFAULT, "P") * (edgeCol + 1)`), one
  column here, whatever the window's width. The edge mode is the count of `edgeMultiColumnPos`
  columns Notepad++ draws, those up to 8192 (`NppBigSwitch.cpp:3896-3934`): one column with
  `isEdgeBgMode` is `EDGE_BACKGROUND`, whose `SCI_GETEDGECOLUMN` is the first column; any other
  drawn set is `EDGE_MULTILINE`, which takes `_edgeMultiColumnPos.back()`, the last column read,
  an undrawn one past 8192 included.
- Width with no edge drawn (`EDGE_NONE`, Notepad++'s default): the text area's
  (`GetTextRectangle`, Editor.cxx:1798-1801). Tessera uses the columns Zed lays the editor's text
  out in, `Editor::visible_column_count`, set at every layout and the width Zed's own soft wrap
  uses (`Z/editor/src/element.rs:8654`). It is 2 em narrower than Zed's whole text area
  (`extended_right`), and unknown before the editor's first layout, when the command does nothing.
- Wrapping is `LineLayout::WrapLine` (PositionCache.cxx:347-410) under `LayoutLine`
  (EditView.cxx:446-616) with Notepad++'s defaults (no wrap visual flags, `LINEWRAP_ALIGNED` so
  `SC_WRAPINDENT_SAME`): a line wraps only when the width does not exceed it; a character fits
  only when it ends before the width; the break goes back to the start of the last word after a
  space (C0 controls count as spaces), the spaces staying on the line before, or to where the
  lexer's style changes, whichever comes last (`styles[pos - 1] != styles[pos]`,
  PositionCache.cxx:372-375, under any wrap mode but `SC_WRAP_WHITESPACE`); a word with no such
  break is cut where it overflows (Scintilla does not keep it whole); continuation sublines are
  narrowed by the line's indentation unless that leaves under 15 columns. Each EOL makes a new line
  laid out in turn (Editor.cxx:1819), so a subline is wrapped again on its own.
- The styles are the ones the document's Lexilla lexer gives each byte (`highlight::styles`,
  styled first as far as the lines' end); a document with no current mirror splits as unstyled
  text. A subline keeps the styles its bytes had before any EOL went in, where Scintilla styles
  the inserted EOLs again before laying the next line out.
- Differences: widths count one column per character and a tab to its stop, as a monospaced font
  would (CJK glyphs that take two columns count one); the 20-pixel width floor and the
  combining-character step back are not ported.
- Tests: `split.rs` (hand-derived from `WrapLine`, `a_style_change_is_a_break` and
  `an_edge_sets_the_width_to_its_last_column`), `split_lines_wraps_at_the_editor_s_width`,
  `split_lines_wraps_at_the_edge` and `split_lines_breaks_at_a_style_change`.

## Clickable links (EDIT-URL-1)

`Notepad_plus::addHotSpot` and the scanners before it (`Notepad_plus.cpp:3323-3790`); pure half in
`crates/npp_core/src/url.rs` (`url::find`).

- The scan runs over UTF-16 units of the text (`MultiByteToWideChar`, `:3752`). A candidate starts
  at an ASCII letter after a delimiter (anything but an ASCII letter, digit or `_`, `:3329-3335`) or
  at the text's start, and is a URL when `ftp:// http:// https:// mailto: file://` or one of
  `uriCustomizedSchemes` prefixes it, ignoring case (`:3399-3414`). A non-ASCII letter before a
  scheme therefore counts as a delimiter, as in Notepad++ (`verifyUrlDetection_1b`).
- The end follows `scanToUrlEnd` (`:3474-3570`): host and path, a query of values split by `& + = ;`
  that may be quoted with `' " ` ( [ {`, and a fragment; then one enclosing `'` or `` ` `` and, over
  and over, one trailing `. , : ; ? ! #` or an unbalanced `)`/`]` go (`:3573-3623`).
- `InternetCrackUrl` (`:3646`, WinINet) has no macOS counterpart. Tessera keeps the refusal
  Notepad++'s tests show, a port that is not a decimal number up to 65535 (the whole candidate is
  then skipped, `:3657-3661`); anything else is assumed accepted (unverified against the reference
  build).
- The editor (`crates/tessera/src/links.rs`): `addHotSpot` marks the links of the rows shown,
  from the first row's start to the last row's end (`getVisibleStartAndEndPosition`,
  `ScintillaEditView.cpp:2798-2810`), after every edit and scroll (`NppNotification.cpp:447-452`,
  `:596-603`). config.xml's `URL` (`urlMode`, `NppConstants.h:232-240`) decides: 0 marks nothing
  and opens nothing (`Notepad_plus.cpp:3722-3726`); 2 and 4 underline the link (`INDIC_PLAIN`),
  1 and 3 keep the mark hidden (`INDIC_HIDDEN`, `:3703`); `uriCustomizedSchemes` adds schemes.
  The marks are kept per buffer version and scanned range, so a scroll within the same lines
  scans nothing again. Tessera hardening (audit 0.6.0 ticket 05): only the lines the rows on
  screen show are scanned, the text between their fold placeholders included and the lines a fold
  hides left out, where Notepad++ scans the whole range; a line over 64 KiB is scanned only where
  it is on screen, each piece between placeholders within the screen's width of the edge or
  placeholder it starts or ends at, plus 2 KiB each side, so a fold inside such a line is never
  scanned between its two ends. The marks are made again after a resize too.
- A plain double click on a link (`SCN_DOUBLECLICK` with no modifier,
  `NppNotification.cpp:376-430`, the range's both ends included) puts the caret where the click
  was and opens the link with the system (`cx.open_url`, Notepad++'s `ShellExecute`), subject to
  CFG-DEV-8 below; elsewhere
  the double click selects the word. A link opens on that click only.
- Zed's own link finder is off for every editor (vendored `editor`, `NoUrlFinder`): Cmd-hover,
  Cmd-click, a force click and Open URL take no link and stat no file path by Zed's rules
  (`find_url`, `find_url_from_range` and `find_file`, which returns before it stats a path). The double click
  reaches Tessera through the vendored editor's `DoubleClickHook` (portability ledger).
- **CFG-DEV-8** (owner-delegated decision, 2026-11-20; Finder alias & Open in Default Viewer
  hardening, 2026-11-28). Notepad++ hands every link to `ShellExecute` (`NppNotification.cpp:426`)
  and hands every active document path to `ShellExecute` in `IDM_FILE_OPEN_DEFAULT_VIEWER`
  (`NppCommands.cpp:297-302`). On macOS a `file://` link (or default-viewer open) to an `.app`
  bundle, an executable or a Finder alias starts or redirects to a program, and a scheme an
  application registers starts that application, so one double click on a crafted document (or a
  remapped Open in Default Viewer shortcut) could run a program. Tessera opens only http, https,
  ftp, ftps, sftp and mailto links on the click (`npp_core::url::opens_on_click`). Every other
  link, `file://` and `uriCustomizedSchemes` included, first asks "Open this link?" with Open and
  Cancel, and opens only on Open. The link is never the title. The detail shows it in printable
  ASCII: every character outside 0x21-0x7E (marks, fillers, braille blanks, variation selectors,
  bidi overrides, spaces, every other non-ASCII letter) is percent-encoded byte by byte
  (`links::ascii_shown`). A link longer than 300 characters shows its first 200 and last 80 with
  " … " between them and the line "This link was shortened."; the tail is never dropped. Then
  "Scheme: <scheme>" and, when the link has a host, "Host: <host>", both as the URL standard's
  parser reads the link (`url::Url`: the scheme lowercased, the host after any userinfo, without
  the port, punycode for an internationalized name; a backslash ends a special scheme's host),
  ASCII-encoded. A link the parser refuses gets neither line but "This link could not be
  parsed." When something was encoded, a line says the link contains hidden characters. The refusal
  below shows the link the same way. A `file://` link whose target, after resolving symbolic links,
  is a folder, lies in a `.app` bundle, has an execute bit or effective execute permission
  (`access(X_OK)`), is a Finder alias (`NSURLIsAliasFileKey`, read through the resolved path; a
  lookup that fails refuses it as a file whose location could not be verified), or
  is (or lies in) a file of a type macOS launches or follows when it is opened is refused with a
  message and never opened (`links::checked_file_target` / `links::checked_file_path`), both
  before the question and after confirmation. Those types are `.command`, `.tool`, `.terminal`,
  `.webloc`, `.inetloc`, `.fileloc`, `.app`, `.pkg`, `.mpkg`, `.scpt`, `.scptd`, `.applescript`,
  `.workflow`, `.action`, `.prefPane` and `.jar`, matched in any case on the resolved path. A
  `file://` path that cannot be resolved at double-click time is asked about and then refused
  after confirmation if it still cannot be verified. Both checks run off the UI thread: the
  question waits for the first, and after Open Tessera opens only the verified canonical file URL.
  File › Open in Default Viewer (`IDM_FILE_OPEN_DEFAULT_VIEWER`) classifies the active document
  with `links::checked_file_path`, also off the UI thread, and refuses those targets (and
  unverifiable paths) with the links' alert instead of calling `open_with_system`; an ordinary
  document still opens in its default app. A check's answer goes only to the workspace that asked
  (`links::still_shown`), and for a link only while its editor lives: when the window shows
  another workspace by then, nothing is asked, refused or opened.
- Deviations: the hover style (`INDIC_EXPLORERLINK`, or `INDIC_FULLBOX` for 3 and 4, `:3704`) is
  not drawn, and the underline takes the text's colour, not `STYLE_DEFAULT`'s (`:3728-3729`); the UNC network-path warning (`:399-424`) has no macOS counterpart.
- Tests: `a_link_notepad_plus_plus_rejects_opens_on_no_click`, `a_double_click_opens_an_accepted_link`,
  `a_click_or_cmd_click_opens_no_link`, `a_disabled_link_is_text`,
  `a_link_without_underline_still_opens`, `a_file_link_to_a_program_is_refused`,
  `a_custom_scheme_link_asks_first`, `file_links_to_folders_applications_and_programs_are_refused`,
  `file_links_to_types_that_launch_or_redirect_are_refused`, `a_file_link_to_a_command_file_is_refused`,
  `file_links_to_finder_aliases_are_refused`, `a_finder_alias_link_is_refused_before_and_after_confirmation`,
  `cmd_hover_over_abs_path_runs_no_file_lookup`, `default_viewer_refuses_command_document`,
  `default_viewer_refuses_executable_and_app_bundle_and_opens_txt`,
  `default_viewer_drops_a_result_its_workspace_no_longer_shows`, `a_file_link_is_checked_off_the_ui_thread`,
  `a_file_link_result_is_dropped_when_its_workspace_is_replaced`,
  `the_open_question_shows_hidden_characters_encoded`, `a_shown_link_encodes_everything_but_printable_ascii`,
  `the_scheme_and_host_are_what_the_url_parser_reads`,
  `only_web_transfer_and_mail_links_open_on_the_click`, `url_modes_follow_the_config_value`,
  `the_link_at_a_byte_includes_its_end`, `finds_urls_and_trims_what_notepad_plus_plus_trims` and URL-ORACLE-1,
  `notepad_plus_plus_url_detection_tests`: every `u`/`m` pair of `Test/UrlDetection/verifyUrlDetection_1a`
  and `_1b` (148), expecting Notepad++'s recorded mask (the `ko` line where `expected.result`
  records a `KO`). Run with `TESSERA_NPP_ORACLE=<npp clone>`; skipped without it.

## Word characters and delimiter selection (EDIT-WORD-1)

`npp_core::char_class` (`WordChars`, `word_around`, `delimited`), app
`crates/tessera/src/commands/words.rs`, Preferences > Delimiter.

- **Word characters.** Scintilla's classes (`Document::WordCharacterClass`,
  `scintilla/src/Document.cxx:2049-2100`) with Notepad++'s `wordCharList`: `useDefault` keeps the
  default list, otherwise each character of `charsAdded` is a word character too
  (`ScintillaEditView::setWordChars`/`addCustomWordChars`, `ScintillaEditView.cpp:1610-1654`),
  applied at once (`NPPM_INTERNAL_SETWORDCHARS`, `NppBigSwitch.cpp:2088-2095`). Only ASCII
  counts: a UTF-8 document classes the rest by Unicode category. The list drives the word keys,
  double-click, Delete Word, the word Multi-select and Find commands' word and whole-word checks
  and macro playback's word moves. Deviation: the per-language lists some lexers set
  (`ScintillaEditView.h:954-1047`) are not applied.
- **Word keys.** Zed's word moves classify characters by language, so in a pane editor Tessera
  performs each as the Scintilla message the macro recorder records for it
  (`commands/macros.rs`, `scintilla_message`): ⌥← `SCI_WORDLEFT`, ⌥→ `SCI_WORDRIGHTEND`, their
  ⇧ forms, ⌥⌫ `SCI_DELWORDLEFT` and ⌥⌦ `SCI_DELWORDRIGHTEND` (`Document::NextWordStart`,
  `NextWordEnd`, `Document.cxx:2150-2233`; `Editor::DelWordOrLine`, `Editor.cxx:3858-3925`).
  Carets Zed would merge are left to Zed's own action.
- **Double-click** selects the run of the clicked character's class on both sides, or at a
  line's end the run before it (`Editor::ButtonDownWithModifiers`, `Editor.cxx:4877-4903`;
  `Document::ExtendWordSelect`, `Document.cxx:2115-2141`). Deviation: the clicked character is
  the one after the caret the first click left, since Zed rounds a click to the nearest edge;
  a drag after the double-click extends by Zed's words.
- **Delimiter selection** (`NppNotification.cpp:230-375`): ⌘+double-click (Notepad++'s
  Ctrl, CMD-MAC-1) selects what lies between `leftmostDelimiter` and `rightmostDelimiter`
  around the click, the delimiters left out, in the clicked line or, with "Allow on several
  lines" (`delimiterSelectionOnEntireDocument`), the document. With one character for both, the
  nearest at or before the click and at or after it, a `"` after a backslash skipped; with two,
  the innermost matched pair holding the click. The anchor goes after the left delimiter and the
  caret on the right one. With no pair the word selection stays.
- **Preferences > Delimiter** (`preferenceDlg.cpp:6529-6705`): the two radios, the added
  characters (at most 258), the Open and Close boxes (one character, kept as its number, NUL
  when empty, which the next read replaces by the default) and "Allow on several lines". The
  word-character warning line is not shown.
- Tests: `char_class::tests::added_word_characters`, `char_class::tests::delimiter_selection`,
  `preferences::tests::delimiter_boxes_keep_numbers`,
  `words::tests::word_keys_follow_the_word_characters`,
  `words::tests::double_click_selects_words_and_delimited_text`.

## Implementation decisions (M2)

ADR 0015 records these with their rejected alternatives.

- **Two Zed panes are the two views.** Each tab is a Zed item, an `Editor` over the document's
  `language::Buffer`; caret, scroll and folds live per editor (VIEW-REF-1). A third pane never
  exists (`Pane::set_can_split`, `workspace/src/pane.rs:842`; test `third_pane_never_exists`).
  Rejected: Zed's N panes, since the session has two views.
- **Tab bars** are Zed's pane tab bars, with no macOS window tabbing.
- **Reload** is Zed's, with the vendored `language` patch of ADR 0016.
- **Questions** are Tessera's close sequence on every close of one or more documents; the tab's
  own closes reach it through a hook in the vendored `workspace` crate's pane (VIEW-CLOSE-1).
  Quit and window close run the same sequence before Zed's, which then asks nothing.

## Fixtures to capture (M2)

`VIEW-01` move vs clone, including the only-tab no-op; `VIEW-02` close order with MRU on and off;
`VIEW-03` closing the last tab of each view and view hiding; `VIEW-04` open over a clean `new 1`;
`VIEW-05` open an already-open path in another case; `VIEW-06` missing path with and without its
folder; `VIEW-07` external modify / delete / restore under each Auto-detection value, clean and
dirty; `VIEW-08` quit with dirty buffers with snapshot mode on and off and a deleted payload;
`VIEW-09` crash after edits in two tabs (Notepad++ snapshotted only the active one since the last
switch; Tessera, under SES-EX-3, both);
plus the session fixtures `SES-01…06`.

## Comments (EDIT-CMT-1, M4)

`npp_core::comment` ports the five Edit > Comment/Uncomment commands (`NppCommands.cpp:2201-2219`)
over the text and the main selection. It returns the edits in Scintilla's order and the selection
Notepad++ sets. The fixtures are in `crates/npp_core/src/comment/tests.rs`.

- **Line comment** (`doBlockComment`, `Notepad_plus.cpp:5529-5834`): toggle, comment and uncomment
  work line by line from the indent. Empty and blank lines are skipped, and a selection ending at
  column 0 leaves that line out. The space after the symbol is hard coded (`:5622-5627`) and there
  is no setting for it. Uncomment matches the symbol without regard to case, and removes the space
  if there is one. BaanC gets no space, comments at line start and comments empty lines; Fortran 77
  comments at line start (`:5655-5658`).
- **No line symbol, stream symbols present** (`:5578-5604`): toggle and comment do not call
  `doStreamComment`. They wrap each selected line in `start` + space and space + `end`, and
  toggle unwraps a line that is already wrapped. Uncomment delegates to
  `undoStreamComment(false)`. An uncomment that finds no line comment delegates the same way
  (`:5827-5831`). With neither symbol, nothing happens.
- **Stream comment** (`doStreamComment`, `:5836-5928`): wraps the selection, or the line from its
  indent when nothing is selected. With no stream symbols it makes a line comment.
- **Stream uncomment** (`undoStreamComment`, `:9008-9217`): removes the stream comment around the
  selection start, else the one around its end, else the first one inside the selection. A space
  on the inner side of each symbol goes too. It repeats until none is left, so nested comments
  unwrap. Symbols are matched without regard to case, and only at a word start
  (`SCFIND_WORDSTART`), so a `*/` right after `)` is not found.

- **In Tessera** (`crates/tessera/src/commands/comment.rs`): the symbols are the document
  language's, langs.xml's first `<Language>` of that id (`Buffer::getCommentLineSymbol`), or a
  UDL's `00`, `03` and `04` Comments words (`extractSymbol`, `Notepad_plus.cpp:5497-5527`,
  `:5553-5567`). BaanC and Fortran 77 take their quirks from the language id. A read-only
  document is left alone, selection included (`:5533`). The edits run on the Notepad++ view (CR
  LF and CR breaks as their bytes) and reach the buffer as one undoable edit through
  `Documents::apply_view_edits`; `comment::disjoint` turns Scintilla's ordered edits into ranges
  of the text before them. The selection Notepad++ sets replaces every selection.

## Binary content (EDIT-BIN-1)

Edit > Paste Special > Copy, Cut and Paste Binary Content (`NppCommands.cpp:555-633`, `:665-707`).

- **Copy and Cut** take `SCI_GETSELTEXT`, the selections' view bytes in document order (NUL and
  each break's real bytes included). Notepad++ puts them on the clipboard as `CF_TEXT` with their
  length in its registered `CF_NPPTEXTLEN` format. Tessera writes them as
  `public.utf8-plain-text` and the length, eight bytes little-endian, as the private type
  `org.tessera.binary-length`. Nothing is selected: nothing happens. Cut then clears every
  selection (`SCI_REPLACESEL ""`).
- **Paste** with the length inserts that many bytes, never more than the text holds (`safeLen`).
  Without it, it inserts the text up to its first NUL, as `SCI_REPLACESEL` reads a C string. Every
  selection is cleared and the bytes go at the main one, the caret after them, as one undoable
  edit through `Documents::apply_view_edits`. Bytes that are not UTF-8 are replaced by U+FFFD
  (ADR 0006: the document is UTF-8).
- Deviation: Scintilla joins a rectangular selection's rows with EOLs; Zed has no rectangular
  selection, so its multiple selections are concatenated as stream selections are.

## Read-Only Attribute in Windows (EDIT-RO-2)

Edit > Read-Only Attribute in Windows (`NppCommands.cpp:2301-2326`) toggles the file's
`FILE_ATTRIBUTE_READONLY` (`toggleReadOnlyFlagFromFileAttributes`, `Common.cpp:1708-1748`) and
then `buf->setFileReadOnly`. macOS's equivalent is the owner write bit (windows-mapping.md).

- The bit is flipped through the document door (`crate::fs::toggle_owner_write`) by
  `safe_save::toggle_owner_write_bound`: the path resolves as a save resolves it, the folder, the
  name and the entry (opened without following a link) must be the document's bound ones, and the
  mode is read and changed on that descriptor (`fstat`, `fchmod`). A set bit is cleared, a clear
  one set; the other bits stay.
- The buffer's read-only state follows: a cleared bit makes it read-only, a set bit makes it
  editable. Zed keeps one read-only flag where Notepad++ keeps the file's and Edit > Read-Only's
  apart, so making the file writable also ends Edit > Read-Only (deviation).
- A refusal (another file at the name, no binding) or a failure shows Notepad++'s title
  "Changing file read-only attribute failed" with the reason; the mode is untouched. Windows' UAC
  retry has no macOS counterpart.
- Only a document read from an existing file has the command; an untitled one does nothing
  (`Notepad_plus.cpp:2788-2795` greys it).

## Date Time order (EDIT-DATE-2)

Edit > Insert > Date Time (short) and (long) insert the time without seconds, a space, then the
short or long date, in the user's region format; with `config.xml`'s `insertDateTime
reverseDefaultOrder="yes"` the date comes first (`NppCommands.cpp:168-194`). Preferences'
Multi-Instance & Date page writes the field (`preference.rc:535`). Tessera:
`commands::edit::date_time`, test `insert_date_time_follows_reverse_default_order`.

## Date Time (customized) (EDIT-DATE-1)

Edit > Insert > Date Time (customized) (`NppCommands.cpp:205-220`) replaces the selection with
config.xml's `insertDateTime customizedFormat` (default `yyyy-MM-dd HH:mm:ss`,
`Parameters.cpp:6895-6899`) formatted at the local time by `getDateTimeStrFrom`
(`MISC/Common/Common.cpp:1635-1673`), ported as `npp_core::date_time::format`.

- Every `t` becomes `\x01` first (`escapeTimeFormat`, `:1591-1603`), quoted or not.
- The time pass (`GetTimeFormatEx`) reads `h`, `hh`, `H`, `HH`, `m`, `mm`, `s`, `ss`; the date
  pass (`GetDateFormatEx`) reads its output: `d`, `dd`, `ddd`, `dddd`, `M`…`MMMM`, `y`, `yy`,
  `yyyy` (three or five `y` as four) and `g`/`gg`.
- Then `\x01\x01` is the AM/PM string and a lone `\x01` its first letter (`unescapeTimeFormat`,
  `:1606-1632`).
- Each pass copies single-quoted text without its quotes (`''` is one quote), so the date pass
  reads text quoted for the time pass. This follows the Windows API's documented rules; it was not
  checked on Windows.
- The names (months, days, AM/PM, era) are `NSDateFormatter`'s in the user's region format, the
  locale Windows' `LOCALE_NAME_USER_DEFAULT` stands for.

## Maintain Indent (EDIT-INDENT-1)

The source is Notepad++ v8.9.9, `PowerEditor/src/Notepad_plus.cpp:3782-4082`. Tessera uses
Zed's `None` for `MaintainIndent="0"` and keeps `PreserveIndent` for `"1"`. With `"2"`,
Zed's setting is `None` and Tessera performs the advanced rules after insertion, before matched
pairs and completion. Macro recording and playback skip native indentation
(`PowerEditor/src/NppNotification.cpp:202-221`).

- **Enter** (`Notepad_plus.cpp:3837-3883,3893-3908,4024-4037,4061-4078`). LF ends
  the notification sequence in LF and CRLF documents, and CR does so in CR documents.
  Scintilla inserts all line ends before sending any `SCN_CHARADDED` notifications
  (`scintilla/src/Editor.cxx:2565-2570,3326-3362`). Exactly one notification per inserted
  line end triggers indentation (`NppNotification.cpp:202-210`). Tessera runs that pass once
  per inserted LF in Zed's buffer. Each pass reads the current main caret, surrounding bytes
  and previous-line indentation after the preceding pass's edits and caret moves
  (`Notepad_plus.cpp:3840-3849,3895-3927`, `ScintillaEditView.cpp:3482-3580`).
  A previous line with zero text bytes ends the operation before the backward search for the
  previous nonempty line. Its line length excludes the EOL
  (`ScintillaComponent/ScintillaEditView.h:553-555`), and whitespace counts as text.
  For languages outside the C-like group and Python, including UDLs, or if the document
  language is unavailable, copy the previous line's indentation when it is positive.
  Tessera has no external lexers (`Notepad_plus.cpp:3851-3860`).
- **C-like Enter** (`Notepad_plus.cpp:3888-3951`). The group is C, C++, Java, C#,
  Objective-C, PHP, embedded JS, JavaScript, JSP, CSS, Perl, Rust, PowerShell, JSON, JSON5,
  TypeScript, Go and Swift. Read the byte before the typed EOL and the byte at the caret,
  with zero outside the document. After `{`, add a tab width. If `}` is next, insert
  another EOL at the main caret. `SCI_INSERTTEXT` leaves just that caret before the inserted
  EOL, so the two following indentation calls address the closing line first, then the inner
  line by number (`Notepad_plus.cpp:3914-3927`, `scintilla/src/Editor.cxx:709-716,6709-6722`).
  If `{` is next, copy the previous indent. Perl, Rust, PowerShell, JSON and JSON5 copy it in the remaining
  cases. The other languages add a tab width after a condition line or subtract a tab width
  when the line before the previous one is a condition and the previous indent is positive.
  Otherwise they copy a positive indent. A condition is the first Boost match of
  `((else[ \t]+)?if|for|while)[ \t]*[(].*[)][ \t]*|else[ \t]*` ending at the line end
  (`Notepad_plus.cpp:3782-3803`).
- **Typed C-like braces** (`Notepad_plus.cpp:3953-4015`). For `{`, scan from caret minus two
  back to the line start, excluding document byte zero. A byte other than space or tab leaves
  the line alone. Otherwise copy the previous nonempty line's indentation, or zero, adding a
  tab width if its first `[ \t]*\{.*` match ends at the line end. For `}`, scan backward
  byte-wise before the typed brace and balance nested braces without consulting style. Align
  with the opener only if it is on a different line. Equal scan endpoints have no match
  (`Notepad_plus.cpp:3805-3832`).
- **Python Enter** (`Notepad_plus.cpp:4024-4060`). Add a tab width if the first
  `:[ \t]*(#|$)` match begins at a byte with Lexilla style `SCE_P_OPERATOR`. Style through
  that byte before reading it. Otherwise copy a positive indent. All three expressions use
  Notepad++'s Boost search with `SCFIND_REGEXP | SCFIND_POSIX`.
- **Columns and caret** (`Notepad_plus.cpp:3844,3925-3927,3944-3949,3991,4015,4051-4057`).
  Tessera applies the rules at the main caret. Tabs advance to the next stop, indent size
  equals tab width, and a negative result clamps to zero. Write tabs and remaining spaces or
  only spaces according to the language's `langs.xml` tab settings or the global defaults.
  Equal column counts retain their existing bytes. Selection endpoints at or past the old
  indent boundary move by the byte delta. When indentation shrinks, endpoints inside the
  removed portion clamp to the new boundary (`ScintillaEditView.cpp:3482-3578,4436-4451`,
  `scintilla/src/Document.cxx:1786-1817`).
- **Multiple selections** (`ScintillaEditView.cpp:3529-3578`). Each indentation call with
  several selections uses the same computed column count. It ignores the requested line number
  and visits selections in index order, reading each range after the preceding edits. It
  indents the line containing the range's start, adjusts that range's saved endpoints, then
  sets its start and end in that order. The other ranges move with the document edits
  (`scintilla/src/Editor.cxx:2849-2855,6191-6197`,
  `scintilla/src/Selection.cxx:54-82,135-143,181-206`).
- **Undo** (`Notepad_plus.cpp:3924-3927,3991,4015,4053-4057`). Scintilla gives each changed
  indentation its own undo group. For Enter at an empty single caret, a second EOL coalesces
  with the typed EOL, so Undo removes the inner indent first, then any changed closing-line
  indent, then the EOLs. For Enter replacing a selection or at multiple carets, one group
  spans all line-end insertions and their notification passes, including both indentation
  calls after a brace split. A multi-selection indentation call also groups all of its own
  edits. Typed braces leave
  their own insertion in the preceding undo step (`scintilla/src/Editor.cxx:2092-2177,3326-3365,6709-6722`,
  `scintilla/src/Document.cxx:1806-1817`, `scintilla/src/UndoHistory.cxx:253-351`).

## Auto-completion and call tips (EDIT-AC-1, M4)

`npp_core::api` reads `autoCompletion/<language>.xml` and builds the completion list and the call
tip. The fixtures are in `crates/npp_core/src/api/tests.rs`, which uses Notepad++'s own `c.xml`
and `sql.xml`.

- **File** (`AutoCompletion::setLanguage`, `AutoCompletion.cpp:1101-1234`): the file is used only
  if it has a `NotepadPlus/AutoComplete/KeyWord`.
  - The defaults are `ignoreCase` on and `( ) , ;`. `Environment` changes each of them by the
    first byte of its value, and `additionalWordChar` adds call-tip identifier bytes.
  - A keyword with a name is listed with a function or keyword icon (`func="yes"`). The list is
    sorted together with the icon suffix `\x1E1000`/`\x1E1001`. With `ignoreCase` the sort
    compares the upper case of signed chars (`:288-305`); without it, it compares unsigned bytes.
- **Reading** (`NppXml.h:39-41`): Notepad++ uses pugixml, and Tessera uses roxmltree.
  - The encoding is guessed as pugixml guesses it (`pugixml.cpp:2064-2117`).
  - roxmltree is stricter. pugixml keeps an undefined entity or a bare `&` as text, skips a DTD
    and its entities, and takes text after the root element. roxmltree refuses all of these, so
    Tessera skips such a file where Notepad++ uses it.
  - None of the 34 shipped files does any of this; `every_shipped_file_reads` parses each one.
  - Tessera also refuses a file over 16 MiB or nested more than 64 elements deep
    (`api::MAX_FILE_BYTES`, `api::MAX_DEPTH`). Notepad++ has no such limits.
- **List** (`showAutoComplete`, `getWordArray`, `:308-457`, `:469-532`): the word is the run of
  word characters before the caret.
  - Function completion with brief mode off shows every keyword while that word is shorter than
    the longest keyword.
  - Brief mode shows the keywords that start with the word.
  - Word completion adds the document's matches of `\<word[^ \t\n\r.,;:"(){}=<>'+!?\[\]]+`. The
    word under the caret is left out, and an all-digit word is skipped when "ignore numbers" is
    on. A document word gets a keyword's icon only on an exact match, and duplicates go.
  - Case is matched as `ignoreCase` says, except that Normal Text always matches case.
  - The list goes to Scintilla as one space-separated string, and its list box splits it at every
    space (`ListBox.cxx:511-535`). So `using static` (`cs.xml:1013`) becomes `using`, with no
    icon, and `static`, with one. Function completion's string ends in a space, which leaves an
    empty last item.
- **Call tip** (`FunctionCallTip.cpp:137-451`): it works from the caret's line, before the caret.
  - It needs at least two bytes before the caret and a line under 253 bytes.
  - String literals in `"` or `'` are skipped, escapes included.
  - Nested calls and parenthesised expressions keep a stack, and `terminal` clears it.
  - The function is the first `KeyWord` of that name with a `func` attribute. If that attribute is
    not `yes`, there is no tip.
  - The arrows cycle the overloads. A parameter index past the current overload switches to the
    first overload with enough parameters. The tip then shows that overload's return value and
    description, but the parameters of the overload it switched from (`:394`).
  - Between updates the loaded function stays while the name before the caret starts with it
    (`strncmp` over its length, `:277-299`): the overload is kept, only the parameter moves,
    and the name shown is the loaded one. Another name loads afresh at the first overload and
    the first parameter, wherever the caret is: `loadFunction`'s `reset` clears the
    `_currentParam` just set (`:276-307`, `:453-456`), so Function Parameters Hint after
    `convert(a, ` first highlights `str`, and the next update moves it. A
    name with no function loads nothing; a longer name that starts with it is then a call with
    nothing to show (`:387-391`). A language change clears it (`setLanguageXML`, `:76-88`)
    (`api::update_call_tip`, `calltip_update_keeps_the_loaded_function`).
- **In the app** (`tessera::autocomplete`; `api_xml_completes_function`,
  `function_parameters_hint_and_overloads`, `typing_shows_tips_and_lists`,
  `every_shipped_file_is_a_languages`):
  - The file is `getApiFileName`'s (`AutoCompletion.cpp:1236-1260`): a UDL's own name,
    JavaScript's embedded `javascript`, else the language's name, in any case. The 34 shipped
    files are built in. CoffeeScript asks for `coffeescript.xml` (`ScintillaEditView.cpp:162`),
    which the installer never ships (it ships `coffee.xml`, `autoCompletion.nsh:128`), so
    CoffeeScript has no list or tip, as in Notepad++. There is no user `autoCompletion` folder
    yet, so a UDL has none either.
  - Function Completion (`IDM_EDIT_AUTOCOMPLETE`, `NppCommands.cpp:3874-3876`) opens the keyword
    list in Zed's completion menu. Word Completion stays Zed's action; Zed's own word list while
    typing is off (`completions.words`), so the list typed into is Notepad++'s.
  - Typing follows Notepad++'s defaults (`Parameters.h:822-828`): a word character opens the
    keyword and word list from the first character, and `(` or `,` shows and moves the call tip
    (`AutoCompletion::update`, `:1047-1084`). A character the tip takes opens no list
    (`:1056-1062`), and a list that opens closes the tip (`ScintillaBase.cxx:268-269`).
  - The call tip is a block under the row where it opened (`_startPos`), its current parameter
    in blue, `\x01`/`\x02` drawn as ▲/▼. Function Parameters Hint shows it whatever was typed;
    Previous and Next cycle the overloads only while it shows (`NppCommands.cpp:3886-3896`,
    `FunctionCallTip.cpp:108-125`). Closing it puts the overload back to the first (`:127-135`).
  - It closes on Escape and on any key bound to an action other than the sideways arrows and
    Backspace (`ScintillaBase.cxx:186-201`), on a caret that leaves its row or goes before where
    it opened, and when the caret is no longer in a call. Any click in the text closes it,
    also one on its row after where it opened or one that leaves the caret where it is, with
    the left button, Shift held or not, or the right one (`ButtonDownWithModifiers`,
    `RightButtonDownWithModifiers`, `CancelModes`, `ScintillaBase.cxx:585-598`): a selection
    change that begins Zed's pending mouse selection is a click, and the selection ends with the
    button, so a tip shown after a click still lives through a move sideways
    (`a_click_closes_the_tip`, `clicks_of_every_kind_close_the_tip`). A right-click inside the
    selection changes no selection in Zed (`mouse_context_menu.rs:193-199`), so the editor's
    context menu opening closes it instead (`a_right_click_in_the_selection_closes_the_tip`).
    A language change closes it and
    forgets the loaded function, also for a language with no file, so Previous and Next have
    nothing left to cycle (`setLanguageXML`, `FunctionCallTip.cpp:77-87`, from
    `AutoCompletion.cpp:1180-1186`; `a_language_change_closes_the_tip`). A change to another
    `LangType` that takes the same file (SQL to a UDL named `sql`) closes it too, since
    `setLanguage` returns early only for the same `LangType` (`AutoCompletion.cpp:1101-1104`;
    `a_language_change_to_the_same_file_closes_the_tip`).
  - Tessera deviations. Zed's menu selects its first row and cannot select another, so the
    keyword list starts at the first keyword the word starts, which Scintilla selects
    (`AutoComplete.cxx:189-245`); with none, there is no list (`autoHide`). The rows above it
    are not listed. Zed's fuzzy filter is off (it would re-sort by score): each character typed
    builds the list again (the list is never reused, `is_incomplete`), from the typing
    defaults, also after Function Completion. The list
    has no function and keyword icons. Clicking the tip's arrows does not cycle it
    (`SCN_CALLTIPCLICK`); the commands do.
  - Insert Selection keys. With `config.xml`'s `insertSelectedItemUseENTER` (`_TAB`) off, Enter
    (Tab) on the list closes it and types a new line (a tab) instead of inserting the selection;
    with `autoCAction` 0 a list opened by a command takes both keys
    (`NppNotification.cpp:630-646`). With `funcParams` off, typing `(` or a separator shows no
    tip; one already shown follows typing, and Function Parameters Hint still shows it
    (`AutoCompletion.cpp:1056`). Tessera: a listener on Zed's `ConfirmCompletion` and
    `ComposeCompletion` that runs before Zed's (`autocomplete::list_key`; test
    `list_keys_and_hints_follow_config_xml`).

## Cut and Copy without a selection (EDIT-LINECOPY-1)

With nothing selected in the editor, Cut copies the caret's line with its EOL and deletes it, and
Copy copies it (`SCI_COPYALLOWLINE`, `SCI_LINEDELETE`), while `config.xml`'s `ScintillaPrimaryView
lineCopyCutWithoutSelection` is `yes`, its default (`Parameters.h:964`); with `no` both do nothing
(`NppCommands.cpp:495-529`). Preferences' Editing 1 page writes the field (`preference.rc:145`).
Tessera: Zed's Cut and Copy already take the line; a listener that runs before them stops them
when the field is `no` and every selection is empty (`edit_keys::guard`, test
`cut_without_a_selection_follows_config_xml`). The menu bar greys Cut and Copy then
(`checkClipboard`, `Notepad_plus.cpp:2710-2731`), with the rest of `checkClipboard` (CMD-STATE-1,
06-commands.md; test `cut_and_copy_grey_without_a_selection_when_config_says`). Deviation: Copy
stays greyed while the Find window's field could copy (`allowCopyAction`, `:2722-2727`).

## Backspace in indentation (EDIT-BKSP-1)

Scintilla's `SCI_SETBACKSPACEUNINDENTS` decides what Backspace does in a line's leading spaces:
off, it deletes one character; on, it goes back to the previous tab stop. Notepad++ sets it from
the document's `langs.xml` language when that language has `tabSettings`, else from `config.xml`'s
`TabSetting backspaceUnindent`, default `no` (`setTabSettings`, `ScintillaEditView.cpp:4436-4451`;
`Parameters.h:740`). Zed always goes back to the tab stop, so with the setting off a listener
that runs before Zed's Backspace deletes one character when every selection is empty and a caret
is in leading spaces (`edit_keys::guard`, test `backspace_in_indentation_follows_config_xml`).
Preferences' Indentation page writes the global field (`preference.rc:344`); its per-language
rows are not in the dialog.

## Auto-insert (EDIT-PAIR-1)

`AutoCompletion::insertMatchedChars` (`ScintillaComponent/AutoCompletion.cpp:856-1041`), run on
`SCN_CHARADDED` (`NppNotification.cpp:202-221`) with `config.xml`'s `auto-insert`
(`Parameters.cpp:6802-6820`). Notepad++ ships every pair off (`Parameters.h:654-661`).

1. Nothing runs unless a pair is on or a `UserDefinePair` exists (`hasAnyPairsPair`,
   `Parameters.h:651`), with one caret only, and never while a macro records or plays
   (`NppNotification.cpp:206`, `:216-218`).
2. A `UserDefinePair` whose opening is typed before a blank or the document's end inserts its
   closing (`:878-887`), checked before the six.
3. `(`, `[`, `{` insert their closing before a blank, the end, or a closing bracket, and are
   remembered with their position (`:891-931`).
4. `"` and `'` step over a remembered quote of their kind (only spaces between, same line), else
   insert a second one between blanks, inside an empty bracket pair, after an opening bracket
   before a blank, or after a blank before a closing bracket (`:933-982`).
5. `)`, `]`, `}` step over a remembered opening's closing on its line with only spaces between
   (`InsertedMatchedChars::search`, `:805-854`; `:994-1031`).
6. `>` in HTML or XML inserts `</name>` for the tag it ends, unless the tag is a closing tag,
   `<?`, a comment, self-closing, longer than 254 bytes, or in HTML a void element compared by
   prefix and ignoring case (`getCloseTag`, `:694-766`).
7. A line break forgets every remembered opening; any other character forgets the ones not on its
   line or after it (`removeInvalidElements`, `:768-794`).

Tessera: the rules are `npp_core::auto_insert`, run from `autocomplete::auto_insert` on
Zed's `InputHandled`, before the call tip. Zed's own `use_autoclose`, `use_auto_surround` and
`jsx_tag_auto_close` are off (`TESSERA_SETTINGS`). Deviations: the record is kept per editor, not
per view, and the check that the caret is not inside an HTML script block (`:696-703`,
`SCE_HJ_START`) is not made, since Tessera's highlighter keeps no Scintilla styles. In a large
document nothing is inserted unless `largeFileRestriction allowAutoCompletion` (VIEW-LARGE-1). The Preferences dialog's six
Auto-Insert checks write the fields (PREF-CTRL-1). Tests: `npp_core::auto_insert` unit tests,
`auto_insert_follows_config_xml`, `auto_insert_closes_an_html_tag`,
`zed_closes_no_bracket_quote_or_tag`.

## Fold and Unfold Current Level (VIEW-FOLD-1)

View > Fold Current Level folds the fold level at the caret and Unfold Current Level unfolds it.
With `config.xml`'s `MISC enableFoldCmdToggable="yes"` (default `no`, `Parameters.h:798`) either
command unfolds the level when it is folded and folds it otherwise (`NppCommands.cpp:2421-2434`,
`isCurrentLineFolded`, `ScintillaEditView.cpp:2630`). Preferences' Editing 1 page writes the field
(`preference.rc:143`). Tessera: Zed's `Fold`, `UnfoldLines` and `ToggleFold` on the active editor
(`commands::fold`, test `fold_current_level_toggles_when_config_says`).

## Smart highlighting (EDIT-SMART-1)

After each selection change or edit (`SCN_UPDATEUI`, `NppNotification.cpp:458-511`), Notepad++
clears the *Smart HighLighting* indicator (29) and, when `SmartHighLight` is `yes`, paints every
occurrence of the main selection (`SmartHighlighter::highlightView`,
`ScintillaComponent/SmartHighlighter.cpp:99-180`):

- The search is Normal mode with whole word and match case from `config.xml`'s
  `SmartHighLight wholeWordOnly` and `matchCase` (`Parameters.cpp:6276-6287`), or with
  `useFindSettings` from the Find dialog's Match whole word only and Match case
  (`FindHistory`, `SmartHighlighter.cpp:46-63`); Tessera reads the dialog's live values once it
  was opened, else `config.xml`'s `FindHistory`.
- With whole word, the selection must be exactly the word at the caret
  (`SCI_WORDSTARTPOSITION`/`SCI_WORDENDPOSITION`, `:127-134`); otherwise it may be no longer
  than the caret's line with its end of line (`:135-141`). An empty selection paints nothing.
- `onAnotherView` paints the other view too, a clone of the same document included; another
  view of a different document loses its old highlight (`:105-113`, `:166-178`). In Tessera
  the other view is each other pane's active editor.
- The colour is the *Smart HighLighting* widget's `bgColor` as a box with alpha 100
  (`ScintillaEditView.cpp:443`, `:454`).

Code: `npp_core::smart_highlight` (the rules), `crates/tessera/src/smart_highlight.rs` (the
painting). Zed's own `selection_highlight` is off (`preferences::zed_settings`), so nothing else
lights occurrences. Tests: `smart_highlight::tests` in both crates.

Like Notepad++, Tessera searches only the lines on screen: those of the first visible display
row and of the `min(rows on screen, 400)` rows after it (`MAXLINEHIGHLIGHT`,
`highlightViewWithWord`, `:21`, `:29-97`); each display row maps to its document line
(`SCI_DOCLINEFROMVISIBLE`, `:74`), so lines folded away are not searched; where folds join lines
on one display row, Tessera searches the lines whose text shows between the placeholders. After a scroll
(`SC_UPDATE_V_SCROLL`, `NppNotification.cpp:435-486`) it searches the newly visible lines again
for the word it last painted in that view. Tessera searches again after a window resize too.

Tessera deviations. When the unfocused view scrolls with `onAnotherView`, Notepad++ paints there
the focused view's selected text without the word rules; Tessera repaints the word that view
last showed. In a large document `smart_highlight::refresh` paints nothing unless
`largeFileRestriction allowSmartHilite` (`Buffer.cpp:808-813`; VIEW-LARGE-1).

## Brace matching (EDIT-BRACE-1)

After each selection change or edit (`NppNotification.cpp:469`), `Notepad_plus::braceMatch`
(`Notepad_plus.cpp:3218-3250`) lights the brace at the caret:

- `findMatchingBracePos` (`:3186-3215`) takes the character before the main caret when it is one
  of `[](){}`, else the one after it, and its match by `SCI_BRACEMATCH`
  (`scintilla/src/Document.cxx:3059-3089`): nesting counts, and only a brace of the same Lexilla
  style counts, unless it lies past the end-styled mark (a `)` in a C string never closes a
  `(` outside it). A non-empty selection still matches at its caret.
- A pair lights in *Brace highlight style* (34, `SCI_BRACEHIGHLIGHT`), a lone brace in *Bad brace
  colour* (35, `SCI_BRACEBADLIGHT`), each as the lexer setup styles them (`lexer_setup.rs`);
  no brace lights nothing.
- Search › Go to Matching Brace moves the caret to the match (`SCI_GOTOPOS`); Select All Between
  Matching Braces selects from the first brace through the second (`SCI_SETSEL(min, max + 1)`)
  (`NppCommands.cpp:1943-1962`). Without a match both do nothing.

Code: `npp_core::brace`, `crates/tessera/src/matching.rs`. Zed's own enclosing-pair highlight is
off through the vendored editor's `NoMatchingBracketHighlight` (portability ledger), and the two
commands are Tessera's, no longer Zed's `MoveToEnclosingBracket` and `SelectAroundDelimiters`.
Tests: `brace::tests`, `matching::tests`.

Tessera deviations. A document whose style mirror lags its text (between an edit and its
repaint) is matched with every brace counting, as past the end-styled mark. Notepad++ also lights
the indent guide at the pair's column (`SCI_SETHIGHLIGHTGUIDE`) and greys the two commands when
there is no match (`:3247-3249`); Tessera does neither (Zed draws its own active indent guide;
the menu's enabled state is the menu table's). In a large document `matching::refresh` neither
scans for nor lights a brace unless `largeFileRestriction allowBraceMatch` (`Buffer.cpp:796-801`;
VIEW-LARGE-1): `braceMatch` returns before `findMatchingBracePos` (`Notepad_plus.cpp:3218-3250`,
the check at `:3221-3223`). Tag matching is not gated, as `NppNotification.cpp:469-475` calls `tagMatch` without asking.

## Margins, current line, edge, scrolling and padding (EDIT-LINE-1, EDIT-EDGE-1, EDIT-PAD-1)

`config.xml`'s `ScintillaPrimaryView` (`feedScintillaParam`, `Parameters.cpp:7151-7355`) sets
these in `preferences::zed_settings` and `preferences::apply`:

- Line number width: `lineNumberDynamicWidth` keeps room for at least 3 digits, else 4
  (`updateLineNumberWidth`, `ScintillaEditView.cpp:3581-3611`), Zed's
  `gutter.min_line_number_digits`. Deviation: Zed sizes by the document's line count, where
  Notepad++'s dynamic width counts the last visible line.
- `bookMarkMargin` hide hides the bookmarks (Zed's `gutter.bookmarks`); `folderMarkStyle` none
  hides the fold margin (`gutter.folds`); Notepad++'s box, circle, arrow and simple styles all
  draw as Zed's chevrons.
- EDIT-LINE-1. `currentLineIndicator` 0 draws no current line, 1 its background (Zed's
  `current_line_highlight` `line`), 2 a frame `currentLineFrameWidth` pixels wide in the same
  colour (`NppBigSwitch.cpp:4142-4160`), through the vendored element's `CurrentLineFrame`.
- EDIT-EDGE-1. `edgeMultiColumnPos` with no column is no edge; one column with `isEdgeBgMode`
  paints the text from that column on in *Edge colour* (`EDGE_BACKGROUND`), from the character
  `Document::FindColumn` finds (`scintilla/src/Document.cxx:1886-1906`); otherwise a line at each
  column (`NppBigSwitch.cpp:3911-3938`), Zed's wrap guides in the same colour
  (`crates/tessera/src/edge.rs`, `npp_core::view_style::edge_start`). The background covers the
  rows on screen, as Scintilla draws it line by line (`scintilla/src/EditView.cxx:911`), and is
  computed again after each scroll, edit and resize.
- `scrollBeyondLastLine` scrolls a page past the end (Zed's `scroll_beyond_last_line`
  `one_page`), else stops at the last line.
- Distraction Free pads each side by the width over `distractionFreeDivPart`
  (`Parameters.h:954-961`), Zed's `centered_layout` padding fractions.
- EDIT-PAD-1. `paddingLeft` is blank pixels between the gutter and the text, `paddingRight`
  pixels taken from the right (`SCI_SETMARGINLEFT`/`RIGHT`, `Notepad_plus.cpp:444-448`), through
  the vendored element's `TextPadding`. Deviation: the right padding narrows the wrap width; an
  unwrapped line still draws to the edge.

Tests: `preferences::tests::view_fields_map_to_zed`, `current_line_frame_follows_config`,
`edge::tests`, `view::tests::padding_narrows_the_text`.

## Tag matching (EDIT-TAG-1)

Right after brace matching, on each selection change or edit (`NppNotification.cpp:469-475`),
with `TagsMatchHighLight` on, `XmlMatchedTagsHighlighter::tagMatch`
(`PowerEditor/src/ScintillaComponent/xmlMatchedTagsHighlighter.cpp:592-680`) lights the tag at
the caret and its match, ported function by function in `npp_core::xml_tags` over the hypertext
lexer's styles:

- Only in XML, HTML, PHP, ASP and JSP (`:601`); in PHP inside `<? … ?>`, and in ASP and JSP inside
  `<% … %>`, nothing (`:605-621`). XML, and HTML in a `.xhtml` file, match tag names by case
  (`:575`); the others fold case as Scintilla's search does.
- The caret must lie after a `<` with no `>` between them; a `<` or `>` in a string or comment is
  skipped and a CDATA `<` is no tag (`getXmlMatchedTagsPos`, `:137-388`). In an open tag the
  search runs forward for its close tag, counting nested tags of the same name; in a close tag,
  back for its open tag. A self-closed tag lights alone.
- Every search is `SCI_FINDTEXTFULL` (`findText`, `:564-590`), Scintilla's `Document::FindText`
  (`Document.cxx:2352-2485`): the search text (`<name`, `</name`, `<`, `>`) is folded once per
  search and each position is compared until its first differing character, so a long tag with no
  match costs one pass over the document, not one fold of the name per position.
- Indicator 27 (*Tags match highlighting*, default `8000FF`) covers the close tag, `<name` and the
  open tag's `>` (or `/>`); with `TagAttrHighLight`, indicator 26 (*Tags attribute*, default
  yellow) covers each `key`, `key=value` or quoted value (`getAttributesPos`, `:29-133`). Both are
  round boxes with alpha 100 under the text (`ScintillaEditView.cpp:446-469`), Tessera's
  background layers `matching::TAG_KEY` and `ATTR_KEY`.
- Turning either option off clears its paint at once (`preferenceDlg.cpp:5198-5214`).
- `HighLightNonHtmlZone` is read and written (`Parameters.cpp:6297`, `:7888`) and used nowhere in
  Notepad++ 8.9.9; Tessera keeps it the same way.
- Deviation: the indent guide highlight between a multi-line pair (`:661-674`) is Zed's own active
  indent guide.
- Deviation: from a close tag, Notepad++ ends the open tag's lit name at the close tag name's byte
  length (`:264`), which falls inside a character when case folding matched a name of another
  byte length (`K`, U+212A, folds to `k`). Tessera ends it where `<name` matched, so every lit
  offset is a character boundary (`offsets_fall_on_characters_beyond_ascii`).

- `findOpenTag` (`:390-452`) runs `findCloseAngle` (`:455-494`) from every candidate `<name`
  followed by whitespace up to the same bound, which reads the text once per candidate.
  Tessera's answer is the same, as the first `>` outside strings and comments at or after a
  position is the same from every start up to it, but it reads each byte once per open-tag
  search: forwards a later candidate reuses the last answer when it lies at or after it, and
  backwards an earlier one reads only up to the last start (security audit run 2,
  `find_close_angle`-quadratic; `candidates_without_a_close_angle_read_each_byte_a_few_times`).

Tests: `npp_core::xml_tags::tests` (`a_long_tag_without_a_match_ends_at_once` for the search
bound), `matching::tests::the_tag_at_the_caret_lights_with_its_match`.

## Selection behavior (EDIT-SEL-1 to EDIT-SEL-4)

- EDIT-SEL-1: `disableSelectedTextDragDrop` (`Parameters.cpp:7346`) turns off dragging the
  selected text (`SCI_SETDRAGDROPENABLED(false)`, `NppBigSwitch.cpp:2765-2766`): Zed's
  `drag_and_drop_selection.enabled`. Test `preferences::tests::drag_and_drop_follows_config`.
- EDIT-SEL-2: `multiSelection` (`Parameters.cpp:7347`, `NppBigSwitch.cpp:2122-2123`) off: a click
  with the multi-cursor modifier places the only caret instead of adding one
  (`SCI_SETMULTIPLESELECTION(false)`); a column selection stays. The vendored `editor` reads the
  `NoMultipleSelection` global in `mouse_left_down`, which `preferences::apply` sets. The
  commands that add a selection add none either: Scintilla's `MultipleSelectAdd` then selects the
  word at the main caret only (`scintilla/src/Editor.cxx:740-746`), so Edit › Multi-select All,
  Next and Skip do that (`commands::edit::multi_select`, a plugin's `NPPM_MENUCOMMAND` too).
  Zed's editor actions at v1.28.1 that add a selection (`EditorElement::register_actions`,
  `element.rs:417-900`), each with a listener in `edit_keys` that runs before Zed's:
  `SelectNext`, `SelectPrevious` and `SelectAllMatches` select the word at the newest caret;
  `AddSelectionAbove`, `AddSelectionBelow`, `SplitSelectionIntoLines` and
  `WrapSelectionsInTag` do nothing. Not gated: `InsertSnippet` (a snippet's repeated tabstop
  becomes several carets; Tessera binds it to no key or menu and runs no language server) and
  `UndoSelection`/`RedoSelection` (they restore selections made earlier). Every other selection
  action moves or resizes the selections there are. Tests
  `preferences::tests::multi_selection_off_keeps_one_caret`,
  `edit_keys::tests::multi_selection_off_adds_no_caret_from_the_keyboard`,
  `commands::edit::tests::multi_select_adds_nothing_while_multi_selection_is_off`,
  `plugins::tests::menu_commands_stay_inside_the_document`.
- EDIT-SEL-3: a right click in the text outside the selection moves the caret there, as
  Scintilla does; with `rightClickKeepsSelection` (`Parameters.cpp:7279`,
  `ScintillaEditView.cpp:839-856`) the selection and caret stay where they are. A right click
  in the margins is unchanged. Test `preferences::tests::right_click_keeps_the_selection_when_asked`.
- EDIT-SEL-4: `selectedTextForegroundSingleColor` (`Parameters.cpp:7282`,
  `ScintillaEditView.cpp:3213-3218`, `NppBigSwitch.cpp:2055-2070`) draws every selection's text
  in *Selected text colour*'s `fgColor` (black where the styles set none), a text layer
  `highlight::refresh_selection_text` sets on each selection change. The Style Configurator
  greys that style's foreground well while the option is off and enables it while it is on, read
  each time the style is shown (`WordStyleDlg.cpp:211-215`, `:1243-1251`, STYLE-CONF-1). Tests
  `preferences::tests::selected_text_takes_one_colour_when_asked`,
  `configurator::tests::the_selected_text_foreground_follows_its_preference`.

## Wrap indent (EDIT-WRAP-1)

- `lineWrapMethod` (`Parameters.cpp:7236-7247`) sets how the rows of a wrapped line start
  (`setWrapMode`, `ScintillaEditView.h:411-415`; Scintilla's `EditView.cxx:584-605`): `default`,
  `SC_WRAPINDENT_FIXED`, at the left edge; `aligned`, the default and any unknown value,
  `SC_WRAPINDENT_SAME`, at the line's own indent; `indent`, `SC_WRAPINDENT_INDENT`, one indent
  size (Notepad++'s indent size is the tab size) past it. Zed's `soft_wrap_indent` `none`,
  `same` and `extra_one` do the same, for every language. Deviation: Scintilla falls back to no
  extra indent when fewer than 15 characters would remain on a row; Zed keeps its own rule.
  Test `preferences::tests::line_wrap_method_maps_to_zed`.

## Virtual space (EDIT-VS-1, none on macOS)

- `virtualSpace` (`Parameters.cpp:7273`, `Notepad_plus.cpp:422-425`, `NppBigSwitch.cpp:2030-2036`)
  adds `SCVS_USERACCESSIBLE | SCVS_NOWRAPLINESTART` to `SCVS_RECTANGULARSELECTION`: the caret may
  rest past a line's end, and typing there fills the gap with spaces. Tessera reads and writes the
  field and gives it no effect. Reason: Scintilla keeps a virtual column on every caret and
  anchor (`SelectionPosition::virtualSpace`), which its motion, editing, clipboard and painting
  read (`Selection.cxx`, `Editor.cxx`, `EditView.cxx`, about 150 uses); Zed's carets are buffer
  positions (`text::Selection<Anchor>`, start and end only) that cannot lie past a line's end, so
  the option would need a new caret type through the `text` crate and every editor path, not one
  contained vendored hook. Column selections stop at each line's end for the same reason.

## EDIT-COLSEL-1 — Column selection to multi-editing

`ScintillaPrimaryView columnSel2MultiEdit` (`Parameters.cpp:7348`; Preferences › Editing 2 ›
Enable Column Selection to Multi-Editing, `preference.rc:158`). On, its default, Left, Right,
Up, Down, Home and End in a column selection make a caret of each of its lines
(`ScintillaEditView.cpp:797-822`), which Zed's column selection already is. Off, the key leaves
Scintilla's rectangle as one caret: Left, Up and Home from the rectangle's start, Right, Down and
End from its end; Left and Right stop there, and the others then move
(`Editor::HorizontalMove`, `scintilla/src/Editor.cxx:3815-3832`; `CursorUpOrDown`, `:3420-3431`).
The listener is `commands::column::init`. A column selection is several selections that all keep
a column goal. Departures: Return and Backspace in a column selection with the field off do what
Zed's carets do, where Scintilla's rectangle has its own rules; Escape with the field on keeps
Zed's behaviour; Preferences does not grey the box while Multi-Editing is off, though the saved
value is `no` then (`Parameters.cpp:7618-7619`). Test
`commands::column::tests::a_column_selection_becomes_carets_as_config_says`.
