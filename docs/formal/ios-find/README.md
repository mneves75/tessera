# TesseraIOS Find, Replace and line workers

[IOSFind.tla](IOSFind.tla) covers the shared per-document slot in
[TesseraBoundDocument.swift](../../../ios/TesseraIOS/TesseraIOS/TesseraBoundDocument.swift#L1428)
and the result guards in [EditorScreen.swift](../../../ios/TesseraIOS/TesseraIOS/EditorScreen.swift#L1241).
The bound allows two jobs, two revision advances, and a difference between the
recorded and synchronized load generations.

| Model action | Source and meaning |
| --- | --- |
| `Start` | `runBoundedBackgroundOperation` sets the busy flag before starting detached work. The sheet captures the source revision before admission. A busy request leaves the worker slot intact. |
| `Cancel` | Closing or invalidating a sheet cancels its caller task. The detached job still owns the worker slot until its result arrives. |
| `WorkerReturns` | The document releases the slot when the detached work returns or throws. The sheet separately decides whether to display or apply the completion. |
| `Edit`, `RecordReload`, `SyncReload` | A main-actor edit changes the visible revision. `LockedDocumentState.recordLoaded` may first publish a new load generation on another thread, then `syncFromState` advances the model revision. |
| `Deliver` | Search success checks the current model snapshot. Replace success also checks the snapshot, and line transforms share `applyReplaceAll`'s final revision and reload checks. The Find and Replace error branches check the current visible revision. |

The Replace error control reproduces an obsolete message. Replace starts, its
native operation throws, and a newer model revision becomes visible before the
task resumes and before SwiftUI's change handler cancels it. The error needs the
live snapshot guard even when the caller has not yet been cancelled. The other
controls exercise release-on-cancel, unguarded Find result publication, and a
document write after a recorded but unsynchronized reload.

The model groups synchronized load generation and document revision into one
version token. Visible Find output is guarded against the model's current
snapshot. Model mutation also checks the locked load generation. The model
abstracts away busy messages and the contents of result lists, option changes
and SwiftUI task handle replacement. It starts at worker admission and has no
termination claim for native regex work.
