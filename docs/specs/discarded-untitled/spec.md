# Recover a discarded untitled document

With `rescueDiscardedUntitled` enabled, closing a nonempty dirty untitled document with
No or No to all keeps its current UTF-8 text under the private `rescued/` settings folder.
Neither the rescued file nor its original document appears in the next session. Cancel
preserves the open document and leaves no rescue. A clone is captured only when closing
the last view. A named file and an empty document produce no rescue.

Keep rescue data outside the Notepad++ backup folder. At startup expire Tessera-created
rescues older than `rescuedDocumentsDays` (7 by default, range 1–365). File › Rescued
Documents lists saved rescues. Pick one to open its text as a new dirty untitled document.
After a successful Save or a deliberate discard, remove its original rescue. On failing
to preserve an untitled document, keep it open and show the error.

This extends the No branches of the Notepad++ close sequence without changing what goes
into sessions or snapshots (`PowerEditor/src/NppIO.cpp:1139–1185,1204–1400` at v8.9.9).

## Acceptance

- Enter distinct text in two untitled tabs. Answer No, then Cancel in Close All.
  Both tabs and texts remain open, and no rescue appears. Repeat with No to all and
  verify the two exact payloads and the continuing close sequence.
- Reopen a rescue from the menu. Verify its unsaved text and save it to a new path.
  Confirm that the rescue is removed only after the save.
- Verify 8-day-old rescues are removed on launch with the default interval while a
  recent rescue and unrelated files remain. Disabling rescue leaves new discards off
  and preserves the user's existing settings and session format.
