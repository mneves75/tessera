---- MODULE IOSSaveRecovery ----
EXTENDS Naturals

CONSTANTS CheckPayloadGeneration, CheckSourceBinding, CheckDecodeConsent,
          ConsumeLossyConsent, DiscardOnCancelledPicker, CheckRecoveryClose,
          CheckRecoveryVersion, CheckCopyVersion, CheckPickerIdentity, RequirePickedURL, RestoreDirty, CheckRestoreVersion

Formats == {"reopenable", "needsConversion", "needsUtf8BOM"}
ExportModes == {"original", "utf8", "bom"}
Phases == {"editing", "decodePrompt", "writing", "saveEncodingPrompt",
           "conflictPrompt", "stagingCopy", "copyEncodingPrompt", "picking",
           "copyDelivered", "closing", "dismissed"}
CloseModes == {"normal", "discard", "export"}
PickerOutcomes == {"picked", "cancelled", "empty", "foreign"}
ConsentStates == {"none", "available", "spent"}

InitialFlow ==
  [phase |-> "editing", saveForClose |-> FALSE, gen |-> 0, rev |-> 0, format |-> "reopenable",
   mode |-> "original", copyForClose |-> FALSE, allowLossyCopy |-> FALSE,
   tempReady |-> FALSE, closeMode |-> "normal", wasDirty |-> FALSE, closed |-> FALSE]

VARIABLES doc, flow, violations
vars == <<doc, flow, violations>>

Current == flow.gen = doc.gen /\ flow.rev = doc.rev
CurrentFlow(phase) == [InitialFlow EXCEPT !.phase = phase, !.gen = doc.gen, !.rev = doc.rev]

Init ==
  /\ \E writable \in BOOLEAN, format \in Formats :
     doc = [gen |-> 0, rev |-> 0, writable |-> writable, format |-> format, dirty |-> writable,
            replaced |-> FALSE, bindingMatches |-> TRUE, consent |-> "none"]
  /\ flow = InitialFlow
  /\ violations = {}

ReplaceOriginal ==
  /\ ~doc.replaced
  /\ flow.phase /= "dismissed"
  /\ doc' = [doc EXCEPT !.replaced = TRUE, !.bindingMatches = FALSE]
  /\ UNCHANGED <<flow, violations>>

RecordReload(writable, format) ==
  /\ doc.replaced /\ doc.gen = 0
  /\ flow.phase /= "dismissed"
  /\ doc' = [doc EXCEPT !.gen = 1, !.writable = writable, !.format = format,
                        !.dirty = FALSE, !.bindingMatches = TRUE, !.consent = "none"]
  /\ UNCHANGED <<flow, violations>>

Edit(format) ==
  /\ flow.phase \in {"editing", "copyDelivered"}
  /\ doc.writable /\ doc.rev < 2
  /\ doc' = [doc EXCEPT !.rev = @ + 1, !.format = format, !.dirty = TRUE, !.consent = "none"]
  /\ UNCHANGED <<flow, violations>>

PromptDecodeConsent ==
  /\ flow.phase = "editing" /\ ~doc.writable
  /\ flow' = CurrentFlow("decodePrompt")
  /\ UNCHANGED <<doc, violations>>

ConfirmDecodeConsent ==
  /\ flow.phase = "decodePrompt"
  /\ LET stale == flow.gen /= doc.gen
     IN IF ~doc.writable /\ (~CheckDecodeConsent \/ ~stale)
        THEN /\ doc' = [doc EXCEPT !.writable = TRUE, !.format = "reopenable",
                                   !.dirty = TRUE, !.consent = "none"]
             /\ violations' = (violations \cup (IF stale THEN {"staleDecodeConsent"} ELSE {}))
        ELSE UNCHANGED <<doc, violations>>
  /\ flow' = InitialFlow

ResumeEditing ==
  /\ flow.phase \in {"decodePrompt", "saveEncodingPrompt", "conflictPrompt", "copyEncodingPrompt"}
  /\ flow' = InitialFlow
  /\ UNCHANGED <<doc, violations>>

StartSave(forClose) ==
  /\ flow.phase = "editing"
  /\ doc.dirty /\ doc.writable
  /\ flow' = [CurrentFlow("writing") EXCEPT !.saveForClose = forClose, !.format = doc.format]
  /\ UNCHANGED <<doc, violations>>

FinishSave(ioSucceeds) ==
  /\ flow.phase = "writing"
  /\ LET stale == flow.gen /= doc.gen
         canReadBinding == ~CheckPayloadGeneration \/ ~stale
         needsConsent == flow.format /= "reopenable"
         allowsLossy == doc.consent = "available" \/ (~ConsumeLossyConsent /\ doc.consent = "spent")
         status == CASE ~canReadBinding -> "conflict"
                     [] needsConsent /\ ~allowsLossy -> "encoding"
                     [] (CheckSourceBinding /\ ~doc.bindingMatches) \/ ~ioSucceeds -> "conflict"
                     [] OTHER -> "saved"
         newPhase == CASE ~flow.saveForClose -> "editing"
                       [] status = "saved" -> "closing"
                       [] status = "encoding" -> "saveEncodingPrompt"
                       [] OTHER -> "conflictPrompt"
     IN /\ doc' = [doc EXCEPT
                   !.consent = IF canReadBinding /\ allowsLossy THEN "spent" ELSE @,
                   !.dirty = IF status = "saved" THEN FALSE ELSE @]
        /\ flow' = [InitialFlow EXCEPT !.phase = newPhase, !.gen = flow.gen, !.rev = flow.rev]
        /\ violations' = (violations
              \cup (IF status = "saved" /\ stale THEN {"stalePayload"} ELSE {})
              \cup (IF status = "saved" /\ ~doc.bindingMatches THEN {"lostExternalBytes"} ELSE {})
              \cup (IF status = "saved" /\ needsConsent /\ doc.consent /= "available"
                    THEN {"unconsentedLossySave"} ELSE {}))

AllowLossySaveOnce ==
  /\ flow.phase = "saveEncodingPrompt"
  /\ IF ~CheckRecoveryVersion \/ Current
     THEN /\ doc' = [doc EXCEPT !.consent = "available"]
          /\ violations' = (violations \cup (IF Current THEN {} ELSE {"staleRecovery"}))
     ELSE UNCHANGED <<doc, violations>>
  /\ flow' = InitialFlow

ConvertSaveFormat ==
  /\ flow.phase = "saveEncodingPrompt"
  /\ IF doc.writable /\ doc.rev < 2 /\ (~CheckRecoveryVersion \/ Current)
     THEN /\ doc' = [doc EXCEPT !.rev = @ + 1, !.format = "reopenable",
                                !.dirty = TRUE, !.consent = "none"]
          /\ violations' = (violations \cup (IF Current THEN {} ELSE {"staleRecovery"}))
     ELSE UNCHANGED <<doc, violations>>
  /\ flow' = InitialFlow

BeginOrdinaryClose ==
  /\ flow.phase = "editing"
  /\ ~doc.dirty \/ ~doc.writable
  /\ flow' = CurrentFlow("closing")
  /\ UNCHANGED <<doc, violations>>

BeginExport ==
  /\ flow.phase \in {"editing", "conflictPrompt"}
  /\ LET recovery == flow.phase = "conflictPrompt"
         stale == recovery /\ ~Current
     IN IF CheckRecoveryVersion /\ stale
        THEN /\ flow' = InitialFlow
             /\ UNCHANGED violations
        ELSE /\ flow' = [CurrentFlow("stagingCopy") EXCEPT !.copyForClose = recovery,
                            !.format = doc.format, !.mode = IF recovery THEN "original" ELSE "utf8"]
             /\ violations' = (violations \cup (IF stale THEN {"staleRecovery"} ELSE {}))
  /\ UNCHANGED doc

StageExport(ioSucceeds) ==
  /\ flow.phase = "stagingCopy"
  /\ LET faithful == CASE flow.mode = "original" -> flow.format = "reopenable"
                       [] flow.mode = "utf8" -> flow.format /= "needsUtf8BOM"
                       [] OTHER -> TRUE
         allowed == faithful \/ (flow.mode = "original" /\ flow.allowLossyCopy)
         newPhase == CASE ~allowed -> "copyEncodingPrompt"
                       [] ioSucceeds -> "picking"
                       [] OTHER -> "editing"
     IN flow' = [flow EXCEPT !.phase = newPhase, !.tempReady = (newPhase = "picking")]
  /\ UNCHANGED <<doc, violations>>

RetryExport(chooseLossy) ==
  /\ flow.phase = "copyEncodingPrompt"
  /\ IF CheckRecoveryVersion /\ ~Current
     THEN /\ flow' = InitialFlow
          /\ UNCHANGED violations
     ELSE /\ flow' = [flow EXCEPT !.phase = "stagingCopy", !.allowLossyCopy = chooseLossy,
                            !.mode = IF chooseLossy THEN "original"
                                     ELSE IF @ = "utf8" \/ (@ = "original" /\ flow.format = "needsUtf8BOM")
                                          THEN "bom" ELSE "utf8"]
          /\ violations' = (violations \cup (IF Current THEN {} ELSE {"staleRecovery"}))
  /\ UNCHANGED doc

PickerReturned(outcome) ==
  /\ flow.phase = "picking"
  /\ ~(CheckPickerIdentity /\ outcome = "foreign")
  /\ LET picked == outcome \in {"picked", "foreign"} \/ (outcome = "empty" /\ ~RequirePickedURL)
         continue == flow.copyForClose /\ (picked \/ DiscardOnCancelledPicker)
     IN /\ flow' = IF continue THEN [flow EXCEPT !.phase = "copyDelivered", !.tempReady = FALSE]
                                ELSE InitialFlow
        /\ violations' = (violations
              \cup (IF outcome = "foreign" THEN {"foreignPickerConsumed"} ELSE {})
              \cup (IF continue /\ outcome \in {"empty", "cancelled"} THEN {"cancelledCopyDiscard"} ELSE {}))
  /\ UNCHANGED doc

BeginRecoveryClose(mode) ==
  /\ (mode = "discard" /\ flow.phase = "conflictPrompt")
     \/ (mode = "export" /\ flow.phase = "copyDelivered")
  /\ LET check == IF mode = "export" THEN CheckCopyVersion ELSE CheckRecoveryVersion
         staleAction == IF mode = "export" THEN "staleCopyDiscard" ELSE "staleRecovery"
     IN IF check /\ ~Current
        THEN /\ flow' = InitialFlow
             /\ UNCHANGED <<doc, violations>>
        ELSE /\ doc' = [doc EXCEPT !.dirty = FALSE]
             /\ flow' = [CurrentFlow("closing") EXCEPT !.closeMode = mode, !.wasDirty = doc.dirty]
             /\ violations' = (violations \cup (IF Current THEN {} ELSE {staleAction}))

CloseReturned(success) ==
  /\ flow.phase = "closing"
  /\ LET dismiss == success \/ (~CheckRecoveryClose /\ flow.closeMode /= "normal")
         discardedDirty == ~success /\ flow.wasDirty
         restore == RestoreDirty /\ discardedDirty /\ (~CheckRestoreVersion \/ Current)
     IN /\ flow' = IF dismiss THEN [InitialFlow EXCEPT !.phase = "dismissed", !.closed = success]
                               ELSE CurrentFlow("conflictPrompt")
        /\ doc' = [doc EXCEPT !.dirty = (@ \/ restore)]
        /\ violations' = (violations
              \cup (IF discardedDirty /\ Current /\ ~doc'.dirty THEN {"failedCloseLostDirty"} ELSE {})
              \cup (IF restore /\ ~Current THEN {"dirtyRestoredAfterReload"} ELSE {}))

Next ==
  \/ ReplaceOriginal
  \/ \E writable \in BOOLEAN, format \in Formats : RecordReload(writable, format)
  \/ \E format \in Formats : Edit(format)
  \/ PromptDecodeConsent \/ ConfirmDecodeConsent \/ ResumeEditing
  \/ \E choice \in BOOLEAN :
       StartSave(choice) \/ FinishSave(choice) \/ StageExport(choice) \/ RetryExport(choice)
       \/ CloseReturned(choice)
  \/ \E outcome \in PickerOutcomes : PickerReturned(outcome)
  \/ AllowLossySaveOnce \/ ConvertSaveFormat \/ BeginOrdinaryClose \/ BeginExport
  \/ \E mode \in {"discard", "export"} : BeginRecoveryClose(mode)

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ doc \in [gen : 0..1, rev : 0..2, writable : BOOLEAN, format : Formats, dirty : BOOLEAN,
               replaced : BOOLEAN, bindingMatches : BOOLEAN, consent : ConsentStates]
  /\ flow \in [phase : Phases, saveForClose : BOOLEAN, gen : 0..1, rev : 0..2, format : Formats,
                mode : ExportModes, copyForClose : BOOLEAN, allowLossyCopy : BOOLEAN,
                tempReady : BOOLEAN, closeMode : CloseModes, wasDirty : BOOLEAN, closed : BOOLEAN]

CurrentOriginalPayload == "stalePayload" \notin violations
PreservesExternalOriginal == "lostExternalBytes" \notin violations
CurrentDecodeConsent == "staleDecodeConsent" \notin violations
LossyConsentIsOneShot == "unconsentedLossySave" \notin violations
CancelDoesNotDiscard == "cancelledCopyDiscard" \notin violations
OnlyCurrentRecovery == "staleRecovery" \notin violations
OnlyCurrentCopyDiscards == "staleCopyDiscard" \notin violations
OnlyActivePicker == "foreignPickerConsumed" \notin violations
FailedClosePreservesDirty == "failedCloseLostDirty" \notin violations
ReloadedDocumentKeepsDirtyState == "dirtyRestoredAfterReload" \notin violations
TempFileHasPicker == flow.tempReady = (flow.phase = "picking")
DismissOnlyAfterClose == flow.phase = "dismissed" => flow.closed
====
