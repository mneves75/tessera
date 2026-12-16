# AgentNotesIOS editor save, reload, and inspection state machine

[AgentNotesIosEditor.tla](AgentNotesIosEditor.tla) models `NoteEditorModel` in
[NoteEditorModel.swift](../../../ios/AgentNotesIOS/AgentNotesIOS/Note/NoteEditorModel.swift).

| Model action | Source and meaning |
| --- | --- |
| `TypeEdit` | `updateText(_:)` advances `editRevision` and marks dirty edits relative to `lastPersistedText`. |
| `StartSave`, `FinishSave` | `performSave` runs inside `inFlightSaveTask` (cleared in `defer` on `@MainActor` before waiters resume), checks `loadGeneration` before committing `lastPersistedText`, and checks `editRevision` before committing metadata. |
| `StartFlush`, `FinishFlush` | `flush(recordVersion:)` and `saveIfNeeded(recordVersion:)` await `inFlightSaveTask` and drain newer edits instead of returning early while saving. |
| `Reload` | `reloadFromDisk()` increments `loadGeneration` so pre-reload saves or inspections are discarded on completion. |
| `StartInspect`, `FinishInspect` | `inspectNow()` drops completions whose `(loadGeneration, editRevision)` no longer match the current buffer. |

The three negative controls omit awaiting the active save in `flush`, drop the
`loadGeneration` guard on save completion, and drop the revision guard on
metadata updates.
