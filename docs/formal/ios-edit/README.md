# TesseraIOS canvas edits and undo

[IOSEdit.tla](IOSEdit.tla) models single-range and batched edits, a load on
another thread, EOL normalization, and undo dispatch. The bound is one reload
and three revision advances. Text and line-ending metadata use symbols
representing coherent payloads.

| Model action | Source and meaning |
| --- | --- |
| `Stage`, `FinishEdit` | `applyUtf16RangeEdit` and `applyUtf16MultiRangeEdit` validate edits before publishing text and EOL exceptions. A no-op leaves the revision alone, including when it only moves the caret. `applyCanvasEdit` and `applyMultiRangeCanvasEdit` require the expected generation when committing the snapshot. |
| `RecordLoad`, `SyncLoaded` | `LockedDocumentState.recordLoaded` publishes the new payload and generation. `syncFromState` refreshes the main-actor model and increments its revision and EOL epoch. |
| `Normalize` | `setEol` clears EOL exceptions and advances the epoch used by undo. |
| `InvokeUndo` | The registered single and batch transitions check epoch and load generation. The document checks both again before publishing, and UIKit storage is patched only after the document accepts. |

The state separates the locked payload and the last payload visible to the
editor. A reload can interleave with range-edit preparation, and the generation
comparison stands for the compare-and-set in `LockedDocumentState.setSnapshot`.
The model combines the synchronous canvas and main-actor changes at commit. The
normalization fence is modeled independently of the reload fence. In Swift, a
reload also advances the EOL epoch and invalidates the view's undo actions.

The negative controls commit an invalid batch prefix, commit a no-op, drop the
load-generation compare-and-set, drop the normalization fence, and bypass the
reload-related undo checks. The model abstracts away undo grouping, the layout
of UTF-16 ranges and EOL offsets, and UIKit delegate sequencing. Those remain
implementation-level checks in
[TesseraIOSTests.swift](../../../ios/TesseraIOS/TesseraIOSTests/TesseraIOSTests.swift).

Implementation references are the
[document model](../../../ios/TesseraIOS/TesseraIOS/TesseraBoundDocument.swift#L562),
[document commit](../../../ios/TesseraIOS/TesseraIOS/TesseraBoundDocument.swift#L1475)
and [canvas undo coordinator](../../../ios/TesseraIOS/TesseraIOS/EditorScreen.swift#L801).
