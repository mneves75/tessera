# AgentNotesIOS library refresh and selection-flush ordering

[AgentNotesIosLibrary.tla](AgentNotesIosLibrary.tla) models `LibraryModel` in
[LibraryModel.swift](../../../ios/AgentNotesIOS/AgentNotesIOS/Library/LibraryModel.swift).

| Model action | Source and meaning |
| --- | --- |
| `ChangeQuery`, `SwitchVault` | Advances `refreshGeneration` (and `vaultGeneration` on vault switch) before starting a refresh. |
| `StartScan`, `FinishScan` | Commits `notes`, `folders`, and `skipped` only if `(vaultGeneration, refreshGeneration)` still match the active generation. |
| `FlushSelection`, `MutateNote` | `ensureActiveEditorFlushed` finishes `selectionTask` and `flushActiveEditor` before `createNote`, `renameNote`, `trashNote`, or vault switch runs. |

The three negative controls omit `scanGeneration` checks, omit `vaultGeneration`
checks on scan completion, and omit flushing dirty edits before vault mutations.
