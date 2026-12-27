---- MODULE IOSEdit ----
EXTENDS Naturals

CONSTANTS CommitRejectedBatch, CommitNoOp, CheckEditGeneration, CheckUndoEpoch, CheckUndoGeneration

Payloads == {"original", "single", "batch", "firstRangeOnly", "reloaded"}
Verdicts == {"valid", "rejectedBatch", "noOp"}
Kinds == {"single", "batch"}
UndoEmpty == [available |-> FALSE, gen |-> 0, epoch |-> 0, text |-> "original", mixed |-> TRUE]
NoEdit == [kind |-> "none", verdict |-> "noOp", gen |-> 0]

VARIABLES doc, edit, undo, violations
vars == <<doc, edit, undo, violations>>

Init ==
  /\ doc = [diskGen |-> 0, modelGen |-> 0, epoch |-> 0, rev |-> 0,
            stored |-> "original", visible |-> "original",
            storedMixed |-> TRUE, visibleMixed |-> TRUE]
  /\ edit = NoEdit
  /\ undo = UndoEmpty
  /\ violations = {}

Stage(kind, verdict) ==
  /\ edit = NoEdit
  /\ doc.diskGen = doc.modelGen
  /\ doc.rev < 3
  /\ (verdict = "rejectedBatch" => kind = "batch")
  /\ edit' = [kind |-> kind, verdict |-> verdict, gen |-> doc.modelGen]
  /\ UNCHANGED <<doc, undo, violations>>

RecordLoad ==
  /\ doc.diskGen = 0
  /\ doc' = [doc EXCEPT !.diskGen = 1, !.stored = "reloaded", !.storedMixed = TRUE]
  /\ UNCHANGED <<edit, undo, violations>>

SyncLoaded ==
  /\ edit = NoEdit
  /\ doc.diskGen /= doc.modelGen
  /\ doc.rev < 3
  /\ doc' = [doc EXCEPT !.modelGen = doc.diskGen, !.visible = doc.stored,
                        !.visibleMixed = doc.storedMixed, !.rev = @ + 1, !.epoch = @ + 1]
  /\ UNCHANGED <<edit, undo, violations>>

FinishEdit ==
  /\ edit /= NoEdit
  /\ edit' = NoEdit
  /\ LET stale == edit.gen /= doc.diskGen
         accepted == CASE edit.verdict = "valid" -> TRUE
                       [] edit.verdict = "rejectedBatch" -> CommitRejectedBatch
                       [] OTHER -> CommitNoOp
         replacement == CASE edit.verdict = "noOp" -> doc.visible
                          [] edit.verdict = "rejectedBatch" -> "firstRangeOnly"
                          [] OTHER -> edit.kind
     IN IF accepted /\ (~CheckEditGeneration \/ ~stale)
        THEN /\ doc' = [doc EXCEPT !.stored = replacement, !.visible = replacement,
                                   !.storedMixed = doc.visibleMixed, !.rev = @ + 1]
             /\ undo' = [available |-> TRUE, gen |-> edit.gen, epoch |-> doc.epoch,
                           text |-> doc.visible, mixed |-> doc.visibleMixed]
             /\ violations' = (violations
                   \cup (IF stale THEN {"overwroteLoad"} ELSE {})
                   \cup (IF edit.verdict = "noOp" THEN {"mutatedNoOp"} ELSE {})
                   \cup (IF edit.verdict = "rejectedBatch" THEN {"partialBatch"} ELSE {}))
        ELSE UNCHANGED <<doc, undo, violations>>

Normalize ==
  /\ edit = NoEdit
  /\ doc.diskGen = doc.modelGen
  /\ doc.visibleMixed
  /\ doc.rev < 3
  /\ doc' = [doc EXCEPT !.storedMixed = FALSE, !.visibleMixed = FALSE,
                        !.rev = @ + 1, !.epoch = @ + 1]
  /\ UNCHANGED <<edit, undo, violations>>

InvokeUndo ==
  /\ edit = NoEdit
  /\ undo.available
  /\ doc.diskGen = doc.modelGen
  /\ doc.rev < 3
  /\ undo' = UndoEmpty
  /\ LET staleGen == undo.gen /= doc.diskGen
         staleEpoch == undo.epoch /= doc.epoch
         epochChangedInThisLoad == staleEpoch /\ ~staleGen
     IN IF (~CheckUndoGeneration \/ ~staleGen) /\ (~CheckUndoEpoch \/ ~epochChangedInThisLoad)
        THEN /\ doc' = [doc EXCEPT !.stored = undo.text, !.visible = undo.text,
                                   !.storedMixed = undo.mixed, !.visibleMixed = undo.mixed, !.rev = @ + 1]
             /\ violations' = (violations
                   \cup (IF staleGen THEN {"obsoleteGenerationUndo"} ELSE {})
                   \cup (IF staleEpoch THEN {"obsoleteEpochUndo"} ELSE {}))
        ELSE UNCHANGED <<doc, violations>>
  /\ UNCHANGED edit

Next ==
  \/ \E kind \in Kinds, verdict \in Verdicts : Stage(kind, verdict)
  \/ RecordLoad
  \/ SyncLoaded
  \/ FinishEdit
  \/ Normalize
  \/ InvokeUndo

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ doc \in [diskGen : 0..1, modelGen : 0..1, epoch : 0..3, rev : 0..3,
              stored : Payloads, visible : Payloads, storedMixed : BOOLEAN, visibleMixed : BOOLEAN]
  /\ edit \in [kind : (Kinds \cup {"none"}), verdict : Verdicts, gen : 0..1]
  /\ undo \in [available : BOOLEAN, gen : 0..1, epoch : 0..3, text : Payloads, mixed : BOOLEAN]
  /\ violations \subseteq {"overwroteLoad", "mutatedNoOp", "partialBatch",
                            "obsoleteGenerationUndo", "obsoleteEpochUndo"}

SyncedPayloadAgrees ==
  doc.diskGen = doc.modelGen => (doc.stored = doc.visible /\ doc.storedMixed = doc.visibleMixed)

RejectedBatchAtomic == "partialBatch" \notin violations
NoOpPreservesRevision == "mutatedNoOp" \notin violations
LoadWins == "overwroteLoad" \notin violations
UndoFenced == violations \cap {"obsoleteGenerationUndo", "obsoleteEpochUndo"} = {}
====
