# TesseraIOS save, export and close recovery

[IOSSaveRecovery.tla](IOSSaveRecovery.tla) follows one document with one
external replacement, one reload, and up to two edit revisions. Its single
active flow covers original saves, format recovery, conflict prompts, staging
a copy, a picker callback, and final close. Writes and callbacks can fail.

| Model action | Implementation |
| --- | --- |
| `StartSave`, `FinishSave` | `TesseraBoundDocument.contents` captures the snapshot and load generation. `writeContents` acquires the matching safe-save binding and consumes one-shot encoding consent. The Rust bridge validates reopen fidelity and compares the bound original revision before replacement. |
| `PromptDecodeConsent`, `ConfirmDecodeConsent` | The format sheet records the current load generation. `confirmLossyDecodeOverwriteToUtf8` requires that same load before unlocking the read-only decode and committing the UTF-8 snapshot. This approval is distinct from the one-shot option for an already unlocked document. |
| `AllowLossySaveOnce`, `ConvertSaveFormat` | A close-save encoding warning offers explicit lossy consent or a format repair such as UTF-8 or adding a BOM. `acceptsRecovery(for:)` checks the version that produced the warning before acting. |
| `BeginExport`, `StageExport`, `RetryExport` | The editor can export a standalone UTF-8 copy. Conflict recovery stages an original-format copy and can offer UTF-8, UTF-8 BOM or an explicitly approved lossy copy. Staging uses a temporary output path separate from the original binding. |
| `PickerReturned` | `finishExport(_:succeeded:)` only consumes `pendingExport` for the active picker. Cancellation or an empty selection clears the pending export without discarding edits. A successful copy can continue into recovery close when the export was requested from that flow. |
| `BeginRecoveryClose`, `CloseReturned` | `closeForEditor(discarding:)` clears the expected version's unsaved flag after explicit discard or a successful recovery copy. A failed close keeps the editor open and restores the dirty flag if that discard cleared it on the same version. A successful native close is terminal and permits dismissal and draining the URL queue. |

Source paths are [TesseraBoundDocument.swift](../../../ios/TesseraIOS/TesseraIOS/TesseraBoundDocument.swift),
[DocumentBrowserView.swift](../../../ios/TesseraIOS/TesseraIOS/DocumentBrowserView.swift),
[EditorScreen.swift](../../../ios/TesseraIOS/TesseraIOS/EditorScreen.swift), and
[the Rust write bridge](../../../crates/tessera_ios_core/src/lib.rs).

## Counterexamples

- `MutIgnoreRecoveryClose` takes a recovery action, receives a failed
  `UIDocument.close()` result, and still dismisses the editor. Both the old
  conflict discard callback and the old successful-export continuation ignored
  the close result.
- `MutIgnoreRecoveryVersion` lets an alert opened on an old load act after a
  reload. `MutDiscardAfterStaleCopy` reaches the picker success callback, then
  edits the document before the recovery close starts. The already exported
  copy only contains the earlier snapshot.
- `MutLoseDirtyOnCloseFailure` checks the close result but leaves the failed
  document open with its unsaved flag cleared.
  `MutRestoreDirtyAfterReload` restores the old unsaved flag to a newer loaded
  snapshot. `MutAcceptForeignPicker` and `MutAcceptEmptyPick` exercise the
  picker identity and success conditions.
  `MutDiscardOnCancelledPicker` makes cancellation incorrectly take the same
  recovery continuation as a successful copy.
- The remaining controls bypass the versioned payload, the bound original
  revision, or the decode consent generation, or reuse an encoding consent
  after its first write attempt.

The positive configuration and 12 controls match their expected results.
Everystate 0.4.11 explored 3,416 distinct states through depth 17 in the
positive configuration.

## Boundaries

The model treats the bound write as an atomic attempt, serializes save intents
for one document, and abstracts the locked load generation advance from a
visible edit revision. The [save approval model](../ios-save-approval/README.md) covers overlapping
UIDocument payloads. Both models exclude provider coordination internals
and file or directory durability. Those
filesystem properties have separate [safe-save models](../safe-save/README.md).
The picker state tracks ownership of the pending temporary file and the
continuation, assuming the requested cleanup can succeed. It does not
guarantee a file provider's copy succeeded beyond its reported callback.
Encoding choices are symbolic fidelity classes. Byte-level encoding, rendering,
and actual UIKit presentation and dismissal timing remain separate tests.
