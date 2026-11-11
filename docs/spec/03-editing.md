# 03 — Editing: views, tabs and buffer lifecycle (M2)

Sources at tag `v8.9.9`, paths under `PowerEditor/src/`. Every rule is unverified until its fixture
exists ([14-conformance.md](14-conformance.md)). Editing commands proper (selection, column mode,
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

A clone shares text and undo with its original: one buffer, one Scintilla document, two views.

## Buffer references (VIEW-REF-1)

- Each view attached to a buffer is a reference; per-view caret/scroll position and fold states are
  stored per reference (`Buffer::addReference`/`removeReference`, `Buffer.cpp:748–772`).
- When the last reference goes, the document is released and the buffer destroyed
  (`FileManager::closeBuffer`, `Buffer.cpp:926–939`).
- Tessera: `BufferStore` (ADR 0004) holds the references; showing a buffer in a view is
  `SCI_SETDOCPOINTER`; the store alone calls `SCI_ADDREFDOCUMENT`/`SCI_RELEASEDOCUMENT`, and
  releases only after detaching the document from every view.

## Opening (VIEW-OPEN-1)

`Notepad_plus::doOpen` (`NppIO.cpp:213–440`) and `loadBufferIntoView` (`Notepad_plus.cpp:4921–4958`):

1. A path already open returns that buffer, which is activated; no second buffer is created
   (`NppIO.cpp:305–328`). It is activated in the current view if that view has it, otherwise in the
   other view, which then becomes the current one; it is never cloned
   (`switchToFile`, `Notepad_plus.cpp:5993–6015`). Names are compared case-insensitively (`_wcsicmp`,
   `Buffer.cpp:2468–2482`). Tessera compares canonical paths (symlinks resolved), case-insensitively
   only when the volume is case-insensitive.
2. A path that does not exist, in a folder that does: ask `"<path>" doesn't exist. Create it?`;
   Yes creates an empty file and opens it, No does nothing. Missing folder: error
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
launch in snapshot mode (`Notepad_plus_Window.cpp:436–441`). Tessera checks on
`NSApplication.didBecomeActiveNotification` and on tab activation; no file-system watcher.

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

Tessera safety addition (hardening K1; Notepad++ has no equivalent and rewrites whatever the path
names at save time): Save stays bound to the file that was opened.

- The buffer records the identity of the file its path resolves to — device and inode, after
  following symbolic links — when the file is loaded, reloaded or saved. A deletion found by the
  check above records that no file is there, so Save recreates a file the user kept while the path
  still names nothing (MAC-SAVE-2: a missing file is not a change).
- At Save (not Save As), before any byte is written, the path is resolved again. A different device
  or inode, no file where one was recorded, or a file where a deletion was recorded (VIEW-EXT-1's
  "file back"), is an external change: nothing is written, the
  buffer stays dirty, its status becomes *modified* (or *deleted*), and the question above for that
  status is asked inside the save's own prompt gate. A *No* keeps the edits; the identity is not
  moved, so the next Save asks again until the user reloads or uses Save As.
- A symbolic link that was there at load is followed at Save as before (ENC-SAVE-1): its target's
  identity is the one recorded.
- An editor-style atomic replacement by the same user (a new inode at the same path) is such a
  change too, as MAC-SAVE-2 already asks for a changed file.
- Where a deletion was recorded, any directory entry at the path is a file back, a dangling
  symbolic link included (`lstat`, not `stat`).
- The same check runs a second time inside the write, after the temporary file is written and
  immediately before the target is replaced or created.
- Limits. The binding stops a change that is still in place when Save runs. It does not stop a
  local user who controls the directory and races the save. An independent review on 2026-11-11
  traced the following interleavings from source; none was executed:
  - The write resolves the target path once and caches it. A link can be swapped in before the
    second check and the original restored before that check runs.
  - The temporary file's directory entry can be replaced after creation, and `replaceItemAt`
    then takes whatever entry holds that name.
  - A reader can open the temporary file before its inherited ACL is cleared.
  - The identity is probed after the bytes are read or written, not on the same descriptor.
  - Save As and Save a Copy As take no binding at all.
  - `replaceItemAt` resolves the path again after the second check.
  - An in-place write that keeps the inode is not detected; MAC-SAVE-2's last-write-time question,
    not implemented yet, would cover it.
  Closing these needs a writer that works through directory descriptors (`openat`, `fstat`,
  `renameat`) instead of path resolution.
- Tests: `SaveBindingTests`.

## Snapshots (VIEW-SNAP-1)

`FileManager::backupCurrentBuffer` (`Buffer.cpp:1287–1434`); format and payload naming in
[02-formats/session.md](02-formats/session.md).

- Only the **active** buffer is snapshotted, at three moments: the timer (every
  `snapshotBackupTiming` ms, minimum 1000, `Notepad_plus.cpp:8982–9001`), before another tab or view
  is activated, and at quit. Large files are never snapshotted.
- Dirty and changed since its last snapshot → write the payload, then clear the "changed since
  snapshot" flag. Dirty and unchanged → nothing. Clean with a payload → delete the payload.
- Creating or deleting a payload path rewrites `session.xml` immediately (`Buffer.cpp:1428–1432`),
  so a crash after the first snapshot still finds it.
- An untitled buffer's payload is written to `<payload>.tmp` and then replaces the payload; a named
  file's payload is written in place (`Buffer.cpp:1354–1400`). Tessera writes both atomically.

## Quit (VIEW-QUIT-1)

`WM_CLOSE` (`NppBigSwitch.cpp:2935–3040`):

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

- **Two Scintilla views, documents swapped.** Each view is one `ScintillaView`; activating a buffer
  saves the outgoing buffer's caret, scroll and fold state for that view, then `SCI_SETDOCPOINTER`,
  then applies the language, word characters and EOL mode and restores the incoming buffer's state
  for that view (`ScintillaEditView::activateBuffer`, `ScintillaEditView.cpp:2342–2408`). Rejected:
  one `ScintillaView` per tab — simpler state, but hundreds of views for a large session and a
  different reference-counting model from Notepad++'s.
- **A hidden scratch view in the store**, like Notepad++'s `_pscratchTilla` (`Buffer.cpp:841–847`):
  it creates documents (`SCI_CREATEDOCUMENT`), loads and saves buffers that no view shows, and sends
  the store's `SCI_ADDREFDOCUMENT`/`SCI_RELEASEDOCUMENT`, with undo collection off.
- **Document handle.** The bridge exposes an opaque Objective-C `NPEDocument` (no pointer crosses
  the header); EditorKit's `BufferStore` owns exactly one Scintilla reference per buffer through it
  and releases it when the last view reference goes (VIEW-REF-1).
- **Tab bars** are SwiftUI views of the store's per-view tab lists (titles, dirty and read-only
  marks, close button, pin, drag to reorder and to the other view, context menu); no AppKit window
  tabbing.

## Fixtures to capture (M2)

`VIEW-01` move vs clone, including the only-tab no-op; `VIEW-02` close order with MRU on and off;
`VIEW-03` closing the last tab of each view and view hiding; `VIEW-04` open over a clean `new 1`;
`VIEW-05` open an already-open path in another case; `VIEW-06` missing path with and without its
folder; `VIEW-07` external modify / delete / restore under each Auto-detection value, clean and
dirty; `VIEW-08` quit with dirty buffers with snapshot mode on and off and a deleted payload;
`VIEW-09` crash after edits in two tabs (only the active one was snapshotted since the last switch);
plus the session fixtures `SES-01…06`.
