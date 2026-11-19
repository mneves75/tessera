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

macOS-only rules for these questions. Notepad++'s questions are application-modal message boxes,
so none of this has an upstream line. Tessera shows them as sheets (2026-11-12, found while
investigating verification round 6's A10 event):

- Every question and every Open or Save panel is a sheet on the visible workspace window. It is
  never shown on a sheet already open there, such as an error alert, nor on another key window,
  such as the About panel. Without a visible workspace window, its host is the top-level window
  under the key window's sheets. A question hosted on an alert was destroyed with that alert
  without an answer. The prompt gate then stayed held, so New, Close, Save and Quit were all
  refused until Force Quit.
- A prompt begins only once its window shows no other sheet; until then it waits. AppKit queues an
  alert behind an open sheet, but an Open or Save panel begun that way never appears and never
  answers, so no prompt relies on the queue. An error alert is not a prompt and is shown at once,
  even over a question.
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
- Save As and Save a Copy As bind the destination the moment the panel returns: the file the path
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
- Tests: `SaveBindingTests`; the Save As routes in `PromptGateTests`.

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
  `a_sort_reselects_whole_lines_after_an_error_or_no_change`).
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
  with a-f or A-F, Oct, Bin) and Leading (None, Zeros, Spaces). The fields start as
  `ColumnEditorParam`'s defaults (`Parameters.h:1203-1215`).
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
- Deviation: the fields are not kept between openings or in `config.xml` (Notepad++ keeps them,
  `Parameters.cpp` `ColumnEditor` node), until the settings door exists.
- Tests: `columns_count_as_scintilla`, `caret_mode_inserts_down_to_the_last_line`,
  `inserts_and_messages_follow_the_dialog`, `applied_moves_exceptions_past_insertions`,
  `numbers_go_down_from_the_caret_as_one_undo`, `text_replaces_every_selection`,
  `a_bad_field_keeps_the_dialog_open`.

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
