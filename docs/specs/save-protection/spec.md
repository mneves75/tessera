# Save confirmations

Implement MAC-SAVE-1 and MAC-SAVE-2 for File › Save, Save All, Save As, Save a Copy As,
closing a dirty tab after Yes, the Window dialog, macro playback, and encoding conversion
where it saves. Preserve the Save All confirmation, each caller's cancellation behavior, and
safe_save as the writer. Automatic snapshots and session files retain their current path.
([macOS integration](../../spec/12-macos-integration.md),
`PowerEditor/src/NppIO.cpp:1277,1777–1787,1960–1970` at Notepad++ v8.9.9.)

## Lossy encoding

`warnOnLossySave` is a Tessera preference and defaults to on. Warn with the encoding, count,
first character and line. Cancel is the default. Save Anyway applies to the exact item,
text and encoding from the question. Save as UTF-8 applies the existing conversion before
saving the same item. Stale answers must leave the document dirty. A save without an
interactive answer can write lossy bytes when the preference is off, or when an applicable
approval already matches its exact payload. Save All may continue with the other documents
after a canceled save. A close that needed this save keeps the dirty tab open.
If an external-change question also applies, the encoding choice remains provisional until
Overwrite is accepted.

## External edits

`confirmOverwriteChangedFile` is a Tessera preference and defaults to on. Retain the
modification time from the bound read and advance it after a successful save or reload
through that binding. A watcher acknowledgement after Keep never advances this baseline.
Prompt when the same bound file was modified in place. Cancel is the default. Overwrite
applies only to the observed modification time and intended save. Check that time again
inside the bound writer. A different file or parent folder still refuses the write,
regardless of the preference. Save As to an independently approved destination keeps the
destination checks, including the panel-time modification time when the preference is on.
Use the existing deletion acknowledgement before preparing a missing path for recreation.
A same-file rename follows the new name while retaining the revision of the document's
content. A successful write records the staged file's modification time before publication.
The external change watcher records that same revision, so an edit published immediately
after the save still triggers a reload check.
Worktree discovery excludes the writer's private staging directories so a swap does not make
the original document appear renamed. Tessera's overwrite preference owns the disk question
for its documents. Save As publishes the approved document once.

## Acceptance

- Trigger the warning for a legacy-encoding document that contains an unmappable character.
  While it is pending, switch tabs and, in another run, edit the original text or change its
  encoding. Verify that an answer never saves another tab or approves a changed payload.
  Return and Escape must leave disk bytes unchanged.
- Save All and close exercise Save Anyway, Save as UTF-8 and Cancel. Verify written bytes,
  dirty flags, and that unrelated documents can still save. Macro playback waits for an answer.
- Make an in-place external change and choose Keep at the reload prompt. Save must ask.
  Verify Cancel, approved Overwrite, a second disk change while the question is pending,
  and an independent Save As destination. Verify an inode replacement under both preference
  values still refuses the write. Distinguish a newly missing file from an acknowledged deletion.
- Save both preferences, relaunch, and confirm they leave Notepad++'s `config.xml` unchanged.
