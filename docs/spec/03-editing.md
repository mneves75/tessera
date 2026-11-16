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
  `TCM_INSERTITEM` at `_nbItem`). File > New and Open target the active view.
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
5. Focus goes to the destination view. A pinned buffer goes to the start of the tab bar.

A clone shares text and undo with its original: one buffer, two views.

Tessera (R): the views are Zed's two panes. Move is `workspace::move_item`
(`workspace/src/workspace.rs:12521`); Clone is the editor's `clone_on_split`
(`editor/src/items.rs:880`), a second `Editor` on the same `Buffer` entity, so text and undo are one
(probe `clone_shares_text_and_undo`).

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
2. A path that does not exist, in a folder that does: ask `"<path>" doesn't exist. Create it?`;
   Yes creates an empty file and opens it, No does nothing. Tessera creates it exclusively
   (`O_CREAT | O_EXCL | O_NOFOLLOW` in the real folder; hardening K7.2): a file that appeared at
   the path while the question was open is not touched, and is opened as it is. Missing folder: error
   `"<path>" cannot be opened: Folder "<dir>" doesn't exist.` (`NppIO.cpp:364–425`).
3. If the target view has exactly one tab and its buffer is untitled and not dirty, the opened
   buffer takes that tab and the untitled buffer is closed (`Notepad_plus.cpp:4931–4952`).
4. Opening a session file or workspace file from the open path is deferred to M6.

Files reach this path from File > Open, the Dock, Finder (Open With, drag onto the icon or window)
and command-line arguments; all of them go through VIEW-OPEN-1.

## Closing (VIEW-CLOSE-1)

`Notepad_plus::fileClose` (`NppIO.cpp:1139–1185`), `doClose` (`852–966`), `removeBufferFromView`
(`Notepad_plus.cpp:4960–5035`):

1. No prompt when the buffer is untitled and empty, or still shown in the other view (a clone).
2. A dirty buffer asks *Save file "<name>"?* Yes / No / Cancel; Cancel aborts; Yes saves (a failed
   or cancelled save aborts the close).
3. In snapshot mode the close deletes the buffer's snapshot payload, unless it is a clone.
4. The only tab of a view cannot be closed when it is a clean untitled `new N`.
5. Closing the active tab activates, by default (`_styleMRU = true`, `Parameters.h:782`), the most
   recently used other tab of that view; with MRU off, the tab now at the same index, or the
   previous one when the closed tab was last.
6. Closing the only tab of a view puts a fresh `new N` in its place.
7. If the view now holds a single clean untitled tab and the other view is visible, the view hides
   (`canHideView`, `Notepad_plus.cpp:4898–4908`).
8. An existing file goes to the recent-files list once no view holds it.
9. *Exit on close of last tab* (`TAB_QUITONEMPTY`, off by default) quits when the last tab closes.

Close All, Close All But Current, Close All to the Left / Right, Close All Unchanged and Close All
But Pinned (`IDM_FILE_CLOSEALL*`, `menuCmdID.h:26–50`) use the same rules per buffer; with more than
one dirty buffer the prompt adds *Yes to all* / *No to all* (`fileCloseAll`, `NppIO.cpp:1204–1400`).

Tessera (R), by close path:

- The File menu's closes, Quit and window close run Tessera's close sequence. A dirty buffer asks
  Notepad++'s question (`doSaveOrNot`, `Notepad_plus.cpp:2585`, the string at `:2613`). Yes saves
  through `Pane::save_item` (`workspace/src/pane.rs:2256`); No removes the tab through
  `Pane::remove_item` (`pane.rs:2106`), which does not reload; Cancel stops the sequence.
- Dirty means `Buffer::has_unsaved_edits()` (`language/src/buffer.rs:2518`), not `is_dirty()`:
  that one is false for any read-only buffer (`buffer.rs:2534–2537`), so edits made before
  Read-Only would be closed unasked.
- Zed owns three closes: the tab's close button, middle click and the tab context menu call
  `Pane::close_item_by_id` with `SaveIntent::Close` (`pane.rs:2982`, `:3066`, `:3176`) and reach
  Zed's own question. Tessera's prompt builder (`App::set_prompt_builder`, `gpui/src/app.rs:3102`)
  rewords that question into the one above; Zed names a buffer without a path "untitled"
  (`pane.rs:1937–1951`), which becomes its `new N`. Probe: `zed_close_question_shows_notepad_wording`.
- Zed's *Don't Save* reloads the buffer before closing (`SaveIntent::Skip`, `pane.rs:2268–2276`).
  Tessera's No never does, and text typed while such a reload reads the file keeps the tab
  (`dont_save_then_typing_during_its_reload_keeps_the_tab`, plan ticket 6).
- Rule 5 is Zed's `tabs.activate_on_close`: MRU is `"history"` (`pane.rs:2164`), MRU off is
  `"neighbour"` (`pane.rs:2175`: the tab now at the closed index, else the previous one).
- Rules 6 and 7 with two panes: the plan's probe `emptied_pane_is_removed` decides how an emptied
  pane maps to the fresh `new N` and the hidden view.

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

Tessera (R) runs its own `stat` of each checked file on window activation
(`Context::observe_window_activation`, `gpui/src/app/context.rs:410`; GPUI has no app-level
activation hook) and on `pane::Event::ActivateItem` (`workspace/src/pane.rs:329`). The rules of
`checkFileState` are pure functions in `npp_core`, and the new time is recorded before the question
is asked. Zed's `DiskState`, which follows its file watcher, decides nothing: it lags the watcher.
Zed's own silent reload on `BufferEvent::ReloadNeeded` (`language/src/buffer.rs:1809`, `:3130`,
handled at `project/src/project.rs:4130`) is refused by Tessera's load door (M1's
`Documents::reload`) unless Tessera armed that reload; Zed's reload task then ends at the failed
read (`load_bytes_task.await?`, `buffer.rs:1709`) with the buffer untouched (probe `unarmed_load_leaves_buffer_untouched`).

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
  file is read is kept and the buffer is left in conflict, never overwritten.
- Tessera's No (R) keeps the buffer dirty in Tessera's registry and acknowledges the new time
  through `Buffer::did_reload` (`buffer.rs:1777`) with the saved version kept, so Zed's own conflict
  state does not ask again (probe `acknowledged_time_silences_zeds_conflict`).

macOS-only rules for these questions. Notepad++'s questions are application-modal message boxes,
so none of this has an upstream line. Tessera's rules (first written 2026-11-12 for the Swift build,
after verification round 6's A10 event, where a question destroyed without an answer held the gate
and refused New, Close, Save and Quit until Force Quit):

- Every question is shown in the workspace window by Tessera's prompt builder
  (`App::set_prompt_builder`, `gpui/src/app.rs:3102`), which replaces GPUI's `NSAlert` sheet
  (`gpui_macos/src/window.rs:1804`) for every prompt, Zed's own included. Open and Save panels are
  GPUI's (`App::prompt_for_paths`, `prompt_for_new_path`, `gpui/src/app.rs:2032`, `:2045`).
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
  (save), never from a later look at the path. A deletion found by the check above records that no
  file is there, in the folder already bound, so Save recreates a file the user kept while the
  path still names nothing, in that folder (MAC-SAVE-2: a missing file is not a change). Bytes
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
  - A write in place that keeps the inode (another program truncating and rewriting the file) is
    the same file, so the binding does not see it; MAC-SAVE-2's last-write-time question, not
    implemented yet, would cover it.
  - Bytes restored from a snapshot payload are bound to whatever the path names at restore, which
    is not necessarily the file they were taken from. The app does not restore snapshots yet.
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
(`Parameters.h:871–873`; both settings default on).

Tessera: Quit and window close (`MultiWorkspace::close_window`, `workspace/src/multi_workspace.rs:555`,
reached through Tessera's quit event) run the steps above in Tessera's own sequence: snapshot every
dirty document changed since its payload (SES-EX-3), collect the session, close every tab with
VIEW-CLOSE-1's sequence, write `session.xml`, and only then call `workspace::prepare_windows_to_quit`
(`workspace/src/workspace.rs:12075`) on a workspace with nothing dirty, so Zed asks nothing. In
snapshot mode a dirty buffer goes unasked only once its payload has been read back; a payload that
cannot be read back asks the missing-payload question (`NppIO.cpp:1241`). Cancel stops before
anything is closed. Tessera's settings keep `session.restore_unsaved_buffers` off: Zed's own session
restore is not used. Tests: plan tickets 6 and 8, `kill_after_each_quit_step_loses_no_text` first.

## Launch (VIEW-LAUNCH-1)

`Notepad_plus::loadSession` (`NppIO.cpp:2494–2850`), per file in each view:

- File exists: open it; in snapshot mode with a payload path, load the payload instead and keep the
  file's path and the stored original timestamp.
- File missing but its payload exists (snapshot mode): open the payload under the stored name
  (an untitled buffer keeps `new N`).
- Otherwise: a placeholder when *KeepSessionAbsentFileEntries* is on, else the entry is dropped.
- Then restore language, encoding, user read-only, pinned, RTL, tab colour, bookmarks, folds and
  per-view position; a buffer loaded from a payload is dirty.
- In snapshot mode the launch check (VIEW-EXT-1) compares the stored original timestamp with the
  disk: a file changed since the snapshot asks the dirty-buffer reload question, default No, so the
  restored edits stay in the editor and the disk file is untouched until the user saves.

## Implementation decisions (M2)

ADR 0015 records these with their rejected alternatives.

- **Two Zed panes are the two views.** Each tab is a Zed item, an `Editor` over the document's
  `language::Buffer`; caret, scroll and folds live per editor (VIEW-REF-1). A third pane never
  exists (`Pane::set_can_split`, `workspace/src/pane.rs:842`; test `third_pane_never_exists`).
  Rejected: Zed's N panes, since the session has two views.
- **Tab bars** are Zed's pane tab bars, with no macOS window tabbing.
- **Reload** is Zed's, with the vendored `language` patch of ADR 0016.
- **Questions** are Tessera's: its close and quit sequence for the paths it owns, and
  `set_prompt_builder` for Zed's (VIEW-CLOSE-1). Fallback, taken only if a probe fails: a vendored
  `workspace` crate with a hook in `Pane::save_item`.

## Fixtures to capture (M2)

`VIEW-01` move vs clone, including the only-tab no-op; `VIEW-02` close order with MRU on and off;
`VIEW-03` closing the last tab of each view and view hiding; `VIEW-04` open over a clean `new 1`;
`VIEW-05` open an already-open path in another case; `VIEW-06` missing path with and without its
folder; `VIEW-07` external modify / delete / restore under each Auto-detection value, clean and
dirty; `VIEW-08` quit with dirty buffers with snapshot mode on and off and a deleted payload;
`VIEW-09` crash after edits in two tabs (Notepad++ snapshotted only the active one since the last
switch; Tessera, under SES-EX-3, both);
plus the session fixtures `SES-01…06`.
