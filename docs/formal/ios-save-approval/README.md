# One-shot iOS save approval

[IOSSaveApproval.tla](IOSSaveApproval.tla) complements the [close and export
model](../ios-save-recovery/README.md). An original save may already be queued
when a person accepts a lossy encoding warning. Two snapshots can share a
load generation while containing different text.

The model permits one queued autosave, a close-save, up to two edits per
generation and one provider reload. It explores both orders of the writers,
repeated delivery and completion before either write. A stamp pairs a load
generation with an edit revision. A matching writer may use approval once.
A callback for an older document must leave the newly loaded text open.

| Removed check | Counterexample | Simulator regression |
| --- | --- | --- |
| Snapshot revision | Capture old text, edit it, approve the replacement and deliver the old autosave first. | `testStaleAutosaveCannotConsumeLossyApprovalForNewText` |
| Consumption on use | Deliver the same approved write twice. | The same test retries the approved payload. |
| Revocation on failure | The provider returns before it calls the writer. A later write still has permission. | `testFailedSaveBeforeWritingRevokesLossyApproval` |
| Completion version | Reload during an outstanding save, then offer recovery for the old error on the new text. | `testReloadDuringSaveDoesNotOfferRecoveryForNewDocument` |

The Swift implementation captures a stamp under the snapshot lock and consumes
approval in `bindingForSave`. The displayed edit revision is checked at
`closeForEditor` completion. The two counters have separate owners and are
only compared within their own domains.

Run `docs/formal/check.sh docs/formal/ios-save-approval`. Everystate 0.4.11
explored 126 distinct states to depth 10. The positive check exited 0 and all
four negative controls exited 12. The proof abstracts text, provider I/O and
counter wraparound. It establishes safety within these bounds, without a
liveness claim about external providers.
