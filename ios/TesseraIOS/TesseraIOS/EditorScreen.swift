import SwiftUI

struct EditorScreen: View {
    let document: TesseraBoundDocument
    let onExportUtf8Copy: () -> Void
    let onSaveAndClose: () -> Void

    @State private var showFindSheet = false
    @State private var showFormatSheet = false
    @State private var showLineToolsSheet = false
    @State private var showLossyUnlockDialog = false
    @State private var pendingExportAfterFormatDismiss = false
    @State private var lossyConsentGeneration: UInt64?
    @State private var wrapLines = true
    @State private var statusBanner: String?
    @State private var stats = TextStats(lines: 1, words: 0, chars: 0, bytes: 0)

    private var model: TesseraDocumentModel {
        document.model
    }

    private var documentTitle: String {
        document.fileURL.lastPathComponent
    }

    private var isReadOnly: Bool {
        !model.lossless
    }

    private var isEditingDisabled: Bool {
        isReadOnly || model.isClosing || model.isDocumentEditingDisabled
    }

    var body: some View {
        VStack(spacing: 0) {
            if isReadOnly {
                LosslessWarningBanner(
                    encoding: model.encoding,
                    onRequestUnlock: {
                        lossyConsentGeneration = model.syncedLoadGeneration
                        showLossyUnlockDialog = true
                    }
                )
                .disabled(model.isClosing || model.isDocumentEditingDisabled)
            }

            if let errorMessage = model.lastError {
                ErrorBanner(message: errorMessage) {
                    model.lastError = nil
                    model.lastErrorWasLossy = false
                    model.lastErrorWasDirectoryNotWritable = false
                }
            }

            if let statusBanner {
                StatusFeedbackBanner(message: statusBanner) {
                    self.statusBanner = nil
                }
            }

            EditorCanvas(
                text: model.text,
                revision: model.revision,
                loadGeneration: model.syncedLoadGeneration,
                eolEpoch: model.eolEpoch,
                latestBulkEdit: model.latestBulkEdit,
                wrapLines: wrapLines,
                isReadOnly: isEditingDisabled,
                onApplyMultiRangeEdit: { ranges, replacement, preserveBreaks, canvasGeneration in
                    document.applyMultiRangeCanvasEdit(
                        ranges: ranges,
                        replacement: replacement,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: canvasGeneration
                    )
                },
                onApplyCanvasEdit: { location, length, replacement, preserveBreaks, canvasGeneration in
                    document.applyCanvasEdit(
                        location: location,
                        length: length,
                        replacement: replacement,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: canvasGeneration
                    )
                },
                onApplyUndoDelta: { location, replaceLength, fragment, delta, canvasGeneration, canvasEolEpoch in
                    document.applyUndoDelta(
                        location: location,
                        replaceLength: replaceLength,
                        fragment: fragment,
                        exceptionDelta: delta,
                        expectedLoadGeneration: canvasGeneration,
                        expectedEolEpoch: canvasEolEpoch
                    )
                },
                onApplyBatchUndoDelta: { segments, canvasGeneration, canvasEolEpoch in
                    document.applyBatchUndoDelta(
                        segments: segments,
                        expectedLoadGeneration: canvasGeneration,
                        expectedEolEpoch: canvasEolEpoch
                    )
                },
                onConsumeBulkEdit: { id in
                    document.clearBulkEditIfMatching(id)
                },
                onFallbackTextChange: { updatedText, canvasGeneration in
                    _ = document.updateText(updatedText, expectedLoadGeneration: canvasGeneration)
                }
            )

            EditorStatusBar(
                lines: stats.lines,
                words: stats.words,
                chars: stats.chars,
                encoding: model.encoding,
                eol: model.eol
            )
        }
        .task(id: model.revision) {
            let snapshot = model.text
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let computed = await Task.detached(priority: .utility) {
                TesseraCoreBridge.stats(for: snapshot)
            }.value
            guard !Task.isCancelled else { return }
            stats = computed
        }
        .onAppear {
            document.refreshDocumentState()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIDocument.stateChangedNotification, object: document)) { _ in
            document.refreshDocumentState()
        }
        .confirmationDialog(
            "Convert Lossy-Decoded File to UTF-8?",
            isPresented: $showLossyUnlockDialog,
            titleVisibility: .visible
        ) {
            Button("Save UTF-8 Copy…") {
                onExportUtf8Copy()
            }
            Button("Unlock & Allow Overwriting Original", role: .destructive) {
                let capturedGen = lossyConsentGeneration
                lossyConsentGeneration = nil
                if document.confirmLossyDecodeOverwriteToUtf8(expectedLoadGeneration: capturedGen) {
                    statusBanner = "Unlocked for UTF-8 editing; saving will replace the original file."
                }
            }
            Button("Cancel", role: .cancel) {
                lossyConsentGeneration = nil
            }
        } message: {
            Text("Saving a lossy-decoded \(model.encoding) file in place can permanently replace undecodable bytes.")
        }
        .safeAreaInset(edge: .bottom) {
            EditorGlassBar(
                wrapLines: $wrapLines,
                isReadOnly: isEditingDisabled,
                isClosing: model.isClosing,
                onFind: { showFindSheet = true },
                onFormat: { showFormatSheet = true },
                onLineTools: { showLineToolsSheet = true }
            )
            .padding(.horizontal)
            .padding(.bottom, 6)
        }
        .navigationTitle(documentTitle)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done", action: onSaveAndClose)
                    .disabled(model.isClosing)
            }
        }
        .sheet(isPresented: $showFindSheet) {
            FindReplaceSheet(
                text: model.text,
                encoding: model.encoding,
                eol: model.eol,
                exceptions: model.exceptions,
                documentRevision: model.revision,
                loadGeneration: model.syncedLoadGeneration,
                currentDocumentRevision: { model.revision },
                currentLoadGeneration: { model.syncedLoadGeneration },
                isReadOnly: isEditingDisabled,
                isBackgroundBusy: model.isBackgroundOperationRunning,
                runSearch: { source, pat, matchCase, dotMatchesNewline, currentEol, currentExceptions in
                    try await document.runBoundedBackgroundOperation {
                        try TesseraCoreBridge.regexSearch(
                            text: source,
                            pattern: pat,
                            matchCase: matchCase,
                            dotMatchesNewline: dotMatchesNewline,
                            eol: currentEol,
                            exceptions: currentExceptions
                        )
                    }
                },
                runReplace: { source, pat, rep, matchCase, dotMatchesNewline, currentEncoding, currentEol, currentExceptions in
                    try await document.runBoundedBackgroundOperation {
                        try TesseraCoreBridge.regexReplaceAll(
                            text: source,
                            pattern: pat,
                            replacement: rep,
                            matchCase: matchCase,
                            dotMatchesNewline: dotMatchesNewline,
                            encoding: currentEncoding,
                            eol: currentEol,
                            exceptions: currentExceptions
                        )
                    }
                },
                onApplyReplace: { updatedText, updatedExceptions, expectedRevision in
                    document.applyReplaceAll(
                        text: updatedText,
                        exceptions: updatedExceptions,
                        expectedRevision: expectedRevision
                    )
                },
                onComplete: { message in
                    statusBanner = message
                }
            )
        }
        .sheet(isPresented: $showFormatSheet, onDismiss: {
            if pendingExportAfterFormatDismiss {
                pendingExportAfterFormatDismiss = false
                onExportUtf8Copy()
            }
        }) {
            FormatSheet(
                encoding: Binding(
                    get: { model.encoding },
                    set: { _ = document.updateEncoding($0) }
                ),
                eol: Binding(
                    get: { model.eol },
                    set: { _ = document.updateEol($0) }
                ),
                hasMixedEols: !model.exceptions.isEmpty,
                isReadOnly: isEditingDisabled,
                loadGeneration: model.syncedLoadGeneration,
                errorMessage: model.lastError,
                onNormalizeEols: {
                    guard document.normalizeLineEndings() else {
                        return false
                    }
                    statusBanner = "Normalized all line breaks to \(model.eol)."
                    return true
                },
                onSaveUtf8Copy: {
                    pendingExportAfterFormatDismiss = true
                },
                onConfirmLossyOverwrite: { consentedGen in
                    guard document.confirmLossyDecodeOverwriteToUtf8(expectedLoadGeneration: consentedGen) else {
                        return false
                    }
                    statusBanner = "Unlocked for UTF-8 editing; saving will replace the original file."
                    return true
                }
            )
        }
        .sheet(isPresented: $showLineToolsSheet) {
            LineToolsSheet(
                text: model.text,
                encoding: model.encoding,
                eol: model.eol,
                exceptions: model.exceptions,
                documentRevision: model.revision,
                isReadOnly: isEditingDisabled,
                isBackgroundBusy: model.isBackgroundOperationRunning,
                runTransform: { source, operation, currentEncoding, currentEol, currentExceptions in
                    try await document.runBoundedBackgroundOperation {
                        try TesseraCoreBridge.transformLines(
                            text: source,
                            operation: operation,
                            encoding: currentEncoding,
                            eol: currentEol,
                            exceptions: currentExceptions
                        )
                    }
                },
                onApplyTransform: { updatedText, updatedExceptions, expectedRevision in
                    document.applyLineTransform(
                        text: updatedText,
                        exceptions: updatedExceptions,
                        expectedRevision: expectedRevision
                    )
                },
                onComplete: { message in
                    statusBanner = message
                }
            )
        }
    }
}

private struct LosslessWarningBanner: View {
    let encoding: String
    let onRequestUnlock: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text("Lossy decode (\(encoding)); read-only to protect original bytes.")
                .font(.footnote)
                .lineLimit(2)
            Spacer(minLength: 4)
            Button("Convert…", action: onRequestUnlock)
                .font(.footnote.weight(.semibold))
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color.orange.opacity(0.12))
    }
}

private struct ErrorBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "xmark.octagon.fill")
                .foregroundStyle(.red)
            Text(message)
                .font(.footnote)
                .lineLimit(3)
            Spacer(minLength: 0)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss error")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color.red.opacity(0.12))
    }
}

private struct StatusFeedbackBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(.green)
            Text(message)
                .font(.footnote)
                .lineLimit(2)
            Spacer(minLength: 0)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss message")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color.green.opacity(0.12))
    }
}

private struct EditorCanvas: View {
    let text: String
    let revision: UInt64
    let loadGeneration: UInt64
    let eolEpoch: UInt64
    let latestBulkEdit: PendingBulkEdit?
    let wrapLines: Bool
    let isReadOnly: Bool
    let onApplyMultiRangeEdit: ([(Int, Int)], String, Bool, UInt64) -> MultiRangeEditResult
    let onApplyCanvasEdit: (Int, Int, String, Bool, UInt64) -> CanvasEditResult
    let onApplyUndoDelta: (Int, Int, String, EolExceptionDelta, UInt64, UInt64) -> UInt64?
    let onApplyBatchUndoDelta: ([BatchUndoSegment], UInt64, UInt64) -> UInt64?
    let onConsumeBulkEdit: (UInt64) -> Void
    let onFallbackTextChange: (String, UInt64) -> Void

    var body: some View {
        TesseraTextView(
            text: text,
            revision: revision,
            loadGeneration: loadGeneration,
            eolEpoch: eolEpoch,
            latestBulkEdit: latestBulkEdit,
            wrapLines: wrapLines,
            isEditable: !isReadOnly,
            onApplyMultiRangeEdit: onApplyMultiRangeEdit,
            onApplyCanvasEdit: onApplyCanvasEdit,
            onApplyUndoDelta: onApplyUndoDelta,
            onApplyBatchUndoDelta: onApplyBatchUndoDelta,
            onConsumeBulkEdit: onConsumeBulkEdit,
            onFallbackTextChange: onFallbackTextChange
        )
    }
}

private final class PasteAwareTextView: UITextView {
    private(set) var isPasting = false

    override func paste(_ sender: Any?) {
        isPasting = true
        defer { isPasting = false }
        super.paste(sender)
    }
}

struct TesseraTextView: UIViewRepresentable {
    let text: String
    let revision: UInt64
    let loadGeneration: UInt64
    let eolEpoch: UInt64
    let latestBulkEdit: PendingBulkEdit?
    let wrapLines: Bool
    let isEditable: Bool
    let onApplyMultiRangeEdit: ([(Int, Int)], String, Bool, UInt64) -> MultiRangeEditResult
    let onApplyCanvasEdit: (Int, Int, String, Bool, UInt64) -> CanvasEditResult
    let onApplyUndoDelta: (Int, Int, String, EolExceptionDelta, UInt64, UInt64) -> UInt64?
    let onApplyBatchUndoDelta: ([BatchUndoSegment], UInt64, UInt64) -> UInt64?
    let onConsumeBulkEdit: (UInt64) -> Void
    let onFallbackTextChange: (String, UInt64) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeUIView(context: Context) -> UITextView {
        let view = PasteAwareTextView()
        let fontSize = UIFont.preferredFont(forTextStyle: .body).pointSize
        view.font = .monospacedSystemFont(ofSize: fontSize, weight: .regular)
        view.autocorrectionType = .no
        view.autocapitalizationType = .none
        view.smartDashesType = .no
        view.smartQuotesType = .no
        view.smartInsertDeleteType = .no
        view.alwaysBounceVertical = true
        view.backgroundColor = .clear
        view.textContainerInset = UIEdgeInsets(top: 10, left: 8, bottom: 10, right: 8)
        view.isEditable = isEditable
        view.isSelectable = true
        view.delegate = context.coordinator
        applyWrapConfiguration(to: view, wrapLines: wrapLines)
        view.text = text
        context.coordinator.textView = view
        context.coordinator.syncedRevision = revision
        context.coordinator.syncedLoadGeneration = loadGeneration
        context.coordinator.syncedEolEpoch = eolEpoch
        context.coordinator.lastWrapLines = wrapLines
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.textView = uiView
        if uiView.isEditable != isEditable {
            uiView.isEditable = isEditable
        }
        if context.coordinator.lastWrapLines != wrapLines {
            applyWrapConfiguration(to: uiView, wrapLines: wrapLines)
            context.coordinator.lastWrapLines = wrapLines
        }
        let metadataReset = context.coordinator.syncedEolEpoch != eolEpoch
        if context.coordinator.syncedLoadGeneration != loadGeneration {
            if uiView.markedTextRange != nil {
                uiView.unmarkText()
            }
            uiView.undoManager?.removeAllActions()
            uiView.text = text
            let maxLoc = (text as NSString).length
            uiView.selectedRange = NSRange(location: maxLoc, length: 0)
            context.coordinator.syncedLoadGeneration = loadGeneration
            context.coordinator.syncedEolEpoch = eolEpoch
            context.coordinator.syncedRevision = revision
            context.coordinator.lastAppliedBulkEditId = 0
            context.coordinator.pendingDelegateSync = false
        } else if metadataReset {
            uiView.undoManager?.removeAllActions()
            context.coordinator.syncedEolEpoch = eolEpoch
            if uiView.markedTextRange == nil && !(uiView.text ?? "").utf8.elementsEqual(text.utf8) {
                let previousSelection = uiView.selectedRange
                uiView.text = text
                let maxLoc = (text as NSString).length
                let safeLoc = min(previousSelection.location, maxLoc)
                let safeLen = min(previousSelection.length, maxLoc - safeLoc)
                uiView.selectedRange = NSRange(location: safeLoc, length: safeLen)
            }
            context.coordinator.syncedRevision = revision
        } else if context.coordinator.applyPendingBulkEditIfNeeded(on: uiView, bulkEdit: latestBulkEdit) {
            let appliedId = latestBulkEdit?.id
            if let appliedId {
                Task { @MainActor in
                    onConsumeBulkEdit(appliedId)
                }
            }
        } else if uiView.markedTextRange == nil && !(uiView.text ?? "").utf8.elementsEqual(text.utf8) {
            let previousSelection = uiView.selectedRange
            uiView.text = text
            let maxLoc = (text as NSString).length
            let safeLoc = min(previousSelection.location, maxLoc)
            let safeLen = min(previousSelection.length, maxLoc - safeLoc)
            uiView.selectedRange = NSRange(location: safeLoc, length: safeLen)
            context.coordinator.syncedRevision = revision
        }
    }

    private func applyWrapConfiguration(to view: UITextView, wrapLines: Bool) {
        if wrapLines {
            view.textContainer.widthTracksTextView = true
            view.textContainer.size = CGSize(width: max(view.bounds.width, 320), height: CGFloat.greatestFiniteMagnitude)
            view.alwaysBounceHorizontal = false
        } else {
            view.textContainer.widthTracksTextView = false
            view.textContainer.size = CGSize(
                width: CGFloat.greatestFiniteMagnitude,
                height: CGFloat.greatestFiniteMagnitude
            )
            view.alwaysBounceHorizontal = true
        }
        view.setNeedsLayout()
    }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: TesseraTextView
        weak var textView: UITextView?
        var syncedRevision: UInt64 = 0
        var syncedLoadGeneration: UInt64 = 0
        var syncedEolEpoch: UInt64 = 0
        var lastAppliedBulkEditId: UInt64 = 0
        var undoInvalidationToken: UInt64 = 0
        var lastWrapLines: Bool = true
        var pendingDelegateSync = false

        init(parent: TesseraTextView) {
            self.parent = parent
        }

        @discardableResult
        func applyPendingBulkEditIfNeeded(
            on uiView: UITextView,
            bulkEdit: PendingBulkEdit?
        ) -> Bool {
            guard let bulkEdit,
                  bulkEdit.id != lastAppliedBulkEditId,
                  bulkEdit.loadGeneration == syncedLoadGeneration,
                  bulkEdit.eolEpoch == syncedEolEpoch,
                  uiView.markedTextRange == nil else {
                return false
            }
            lastAppliedBulkEditId = bulkEdit.id
            let previousSelection = uiView.selectedRange
            let oldLength = (bulkEdit.oldFragment as NSString).length
            if bulkEdit.location >= 0 && bulkEdit.location + oldLength <= uiView.textStorage.length {
                uiView.textStorage.replaceCharacters(
                    in: NSRange(location: bulkEdit.location, length: oldLength),
                    with: bulkEdit.newFragment
                )
            } else {
                uiView.text = parent.text
            }
            let maxLoc = uiView.textStorage.length
            let safeLoc = max(0, min(previousSelection.location, maxLoc))
            let safeLen = max(0, min(previousSelection.length, maxLoc - safeLoc))
            let updatedSelection = NSRange(location: safeLoc, length: safeLen)
            uiView.selectedRange = updatedSelection
            registerDeltaTransition(
                on: uiView,
                actionName: bulkEdit.actionName,
                targetGeneration: bulkEdit.loadGeneration,
                targetEolEpoch: bulkEdit.eolEpoch,
                editLocation: bulkEdit.location,
                fromFragment: bulkEdit.oldFragment,
                toFragment: bulkEdit.newFragment,
                fromSelection: previousSelection,
                toSelection: updatedSelection,
                delta: bulkEdit.exceptionDelta.inverted
            )
            syncedRevision = parent.revision
            pendingDelegateSync = false
            return true
        }

        func textView(
            _ textView: UITextView,
            shouldChangeTextIn range: NSRange,
            replacementText text: String
        ) -> Bool {
            handleSingleRangeEdit(textView: textView, range: range, replacementText: text)
        }

        func textView(
            _ textView: UITextView,
            shouldChangeTextInRanges ranges: [NSValue],
            replacementText text: String
        ) -> Bool {
            guard !ranges.isEmpty else {
                return false
            }
            if ranges.count == 1 {
                return handleSingleRangeEdit(
                    textView: textView,
                    range: ranges[0].rangeValue,
                    replacementText: text
                )
            }
            return handleMultiRangeEdit(
                textView: textView,
                ranges: ranges.map(\.rangeValue),
                replacementText: text
            )
        }

        private func handleSingleRangeEdit(
            textView: UITextView,
            range: NSRange,
            replacementText text: String
        ) -> Bool {
            let targetGeneration = syncedLoadGeneration
            let targetEolEpoch = syncedEolEpoch
            guard targetGeneration == parent.loadGeneration,
                  targetEolEpoch == parent.eolEpoch else {
                return false
            }
            if textView.markedTextRange != nil {
                pendingDelegateSync = false
                return true
            }
            guard range.location != NSNotFound else {
                return false
            }
            let isPaste = (textView as? PasteAwareTextView)?.isPasting ?? false
            let preserveBreaks = isPaste || text.containsCarriageReturnCodeUnit
            let priorTextStorage = textView.textStorage as NSAttributedString
            let priorSelection = textView.selectedRange
            let editOutcome = parent.onApplyCanvasEdit(
                range.location,
                range.length,
                text,
                preserveBreaks,
                targetGeneration
            )
            guard editOutcome.accepted else {
                return false
            }
            guard editOutcome.changed else {
                let clampedSelection = max(0, min(editOutcome.selectionLocation, textView.textStorage.length))
                textView.selectedRange = NSRange(location: clampedSelection, length: 0)
                syncedRevision = editOutcome.updatedRevision
                pendingDelegateSync = false
                return false
            }
            if editOutcome.requiresExplicitTextStorageSync {
                let editRange = NSRange(
                    location: editOutcome.widenedLocation,
                    length: editOutcome.widenedLength
                )
                let normalized = editOutcome.normalizedReplacement
                if editOutcome.changed,
                   editRange.location >= 0,
                   editRange.location + editRange.length <= textView.textStorage.length {
                    let replacedSubstring = priorTextStorage.attributedSubstring(from: editRange).string
                    textView.textStorage.replaceCharacters(in: editRange, with: normalized)
                    let clampedSelection = max(0, min(editOutcome.selectionLocation, textView.textStorage.length))
                    let updatedSelection = NSRange(location: clampedSelection, length: 0)
                    textView.selectedRange = updatedSelection
                    let actionName = isPaste ? "Paste" : (text.isEmpty ? "Delete" : "Typing")
                    registerDeltaTransition(
                        on: textView,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        editLocation: editRange.location,
                        fromFragment: replacedSubstring,
                        toFragment: normalized,
                        fromSelection: priorSelection,
                        toSelection: updatedSelection,
                        delta: editOutcome.exceptionDelta.inverted
                    )
                }
                syncedRevision = editOutcome.updatedRevision
                pendingDelegateSync = false
                return false
            }
            pendingDelegateSync = true
            return true
        }

        private func handleMultiRangeEdit(
            textView: UITextView,
            ranges: [NSRange],
            replacementText text: String
        ) -> Bool {
            let targetGeneration = syncedLoadGeneration
            let targetEolEpoch = syncedEolEpoch
            guard targetGeneration == parent.loadGeneration,
                  targetEolEpoch == parent.eolEpoch,
                  textView.markedTextRange == nil,
                  !ranges.contains(where: { $0.location == NSNotFound }) else {
                return false
            }
            let sorted = ranges.sorted { $0.location < $1.location }
            let pairs = sorted.map { ($0.location, $0.length) }
            let isPaste = (textView as? PasteAwareTextView)?.isPasting ?? false
            let preserveBreaks = isPaste || text.containsCarriageReturnCodeUnit
            let result = parent.onApplyMultiRangeEdit(pairs, text, preserveBreaks, targetGeneration)
            guard result.accepted else {
                return false
            }
            guard result.changed, !result.forwardSegments.isEmpty else {
                syncedRevision = result.updatedRevision
                pendingDelegateSync = false
                return false
            }

            let priorSelection = textView.selectedRange
            let priorStorage = textView.textStorage as NSAttributedString
            let storageLength = priorStorage.length
            guard result.forwardSegments.allSatisfy({
                $0.utf16Location >= 0 && $0.utf16Location + $0.utf16Length <= storageLength
            }) else {
                return false
            }

            var replacedFragments: [String] = []
            replacedFragments.reserveCapacity(result.forwardSegments.count)
            for seg in result.forwardSegments {
                replacedFragments.append(
                    priorStorage.attributedSubstring(
                        from: NSRange(location: seg.utf16Location, length: seg.utf16Length)
                    ).string
                )
            }

            textView.textStorage.beginEditing()
            for seg in result.forwardSegments.reversed() {
                textView.textStorage.replaceCharacters(
                    in: NSRange(location: seg.utf16Location, length: seg.utf16Length),
                    with: seg.replacement
                )
            }
            textView.textStorage.endEditing()

            let clampedCaret = max(0, min(result.selectionLocation, textView.textStorage.length))
            let updatedSelection = NSRange(location: clampedCaret, length: 0)
            textView.selectedRange = updatedSelection

            let actionName = isPaste ? "Paste" : (text.isEmpty ? "Delete" : "Typing")
            let inverseSegments = Self.invertBatchSegments(
                result.forwardSegments,
                replacedFragments: replacedFragments
            )
            registerBatchDeltaTransition(
                on: textView,
                actionName: actionName,
                targetGeneration: targetGeneration,
                targetEolEpoch: targetEolEpoch,
                segments: inverseSegments,
                fromSelection: priorSelection,
                toSelection: updatedSelection
            )

            syncedRevision = result.updatedRevision
            pendingDelegateSync = false
            return false
        }

        private static func invertBatchSegments(
            _ segments: [BatchUndoSegment],
            replacedFragments: [String]
        ) -> [BatchUndoSegment] {
            var inverted: [BatchUndoSegment] = []
            inverted.reserveCapacity(segments.count)
            var cumulativeUtf16Delta = 0
            var cumulativeByteDelta = 0
            for (index, seg) in segments.enumerated() {
                let replacementUtf16 = (seg.replacement as NSString).length
                let replacementUtf8 = seg.replacement.utf8.count
                let invLocation = seg.utf16Location + cumulativeUtf16Delta
                let invByteStart = seg.byteStart + cumulativeByteDelta
                inverted.append(BatchUndoSegment(
                    utf16Location: invLocation,
                    utf16Length: replacementUtf16,
                    replacement: replacedFragments[index],
                    byteStart: invByteStart,
                    byteEnd: invByteStart + replacementUtf8,
                    removedLocalExceptions: seg.addedLocalExceptions,
                    addedLocalExceptions: seg.removedLocalExceptions
                ))
                cumulativeUtf16Delta += replacementUtf16 - seg.utf16Length
                cumulativeByteDelta += replacementUtf8 - (seg.byteEnd - seg.byteStart)
            }
            return inverted
        }

        private func registerBatchDeltaTransition(
            on textView: UITextView,
            actionName: String,
            targetGeneration: UInt64,
            targetEolEpoch: UInt64,
            segments: [BatchUndoSegment],
            fromSelection: NSRange,
            toSelection: NSRange
        ) {
            let expectedUndoToken = undoInvalidationToken
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.undoInvalidationToken == expectedUndoToken,
                          target.syncedLoadGeneration == targetGeneration,
                          target.syncedEolEpoch == targetEolEpoch,
                          !segments.isEmpty,
                          let view = target.textView else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    let storage = view.textStorage as NSAttributedString
                    let storageLength = storage.length
                    guard segments.allSatisfy({
                        $0.utf16Location >= 0 && $0.utf16Location + $0.utf16Length <= storageLength
                    }) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    var replacedFragments: [String] = []
                    replacedFragments.reserveCapacity(segments.count)
                    for seg in segments {
                        replacedFragments.append(
                            storage.attributedSubstring(
                                from: NSRange(location: seg.utf16Location, length: seg.utf16Length)
                            ).string
                        )
                    }
                    guard let restoredRevision = target.parent.onApplyBatchUndoDelta(
                        segments,
                        targetGeneration,
                        targetEolEpoch
                    ) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    view.textStorage.beginEditing()
                    for seg in segments.reversed() {
                        view.textStorage.replaceCharacters(
                            in: NSRange(location: seg.utf16Location, length: seg.utf16Length),
                            with: seg.replacement
                        )
                    }
                    view.textStorage.endEditing()
                    let maxLoc = view.textStorage.length
                    let safeLoc = max(0, min(fromSelection.location, maxLoc))
                    let safeLen = max(0, min(fromSelection.length, maxLoc - safeLoc))
                    view.selectedRange = NSRange(location: safeLoc, length: safeLen)
                    target.syncedRevision = restoredRevision
                    let redoSegments = Self.invertBatchSegments(
                        segments,
                        replacedFragments: replacedFragments
                    )
                    target.registerBatchDeltaTransition(
                        on: view,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        segments: redoSegments,
                        fromSelection: toSelection,
                        toSelection: fromSelection
                    )
                }
            }
            textView.undoManager?.setActionName(actionName)
        }

        func textViewDidChange(_ textView: UITextView) {
            guard syncedLoadGeneration == parent.loadGeneration else {
                return
            }
            if pendingDelegateSync {
                pendingDelegateSync = false
                syncedRevision = parent.revision
                return
            }
            parent.onFallbackTextChange(textView.text ?? "", syncedLoadGeneration)
        }

        private func registerDeltaTransition(
            on textView: UITextView,
            actionName: String,
            targetGeneration: UInt64,
            targetEolEpoch: UInt64,
            editLocation: Int,
            fromFragment: String,
            toFragment: String,
            fromSelection: NSRange,
            toSelection: NSRange,
            delta: EolExceptionDelta
        ) {
            let toFragLength = (toFragment as NSString).length
            let expectedUndoToken = undoInvalidationToken
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.undoInvalidationToken == expectedUndoToken,
                          target.syncedLoadGeneration == targetGeneration,
                          target.syncedEolEpoch == targetEolEpoch,
                          let view = target.textView,
                          editLocation >= 0,
                          editLocation + toFragLength <= view.textStorage.length,
                          let restoredRevision = target.parent.onApplyUndoDelta(
                              editLocation,
                              toFragLength,
                              fromFragment,
                              delta,
                              targetGeneration,
                              targetEolEpoch
                          ) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    view.textStorage.replaceCharacters(
                        in: NSRange(location: editLocation, length: toFragLength),
                        with: fromFragment
                    )
                    let maxLoc = view.textStorage.length
                    let safeLoc = max(0, min(fromSelection.location, maxLoc))
                    let safeLen = max(0, min(fromSelection.length, maxLoc - safeLoc))
                    view.selectedRange = NSRange(location: safeLoc, length: safeLen)
                    target.syncedRevision = restoredRevision
                    target.registerDeltaTransition(
                        on: view,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        editLocation: editLocation,
                        fromFragment: toFragment,
                        toFragment: fromFragment,
                        fromSelection: toSelection,
                        toSelection: fromSelection,
                        delta: delta.inverted
                    )
                }
            }
            textView.undoManager?.setActionName(actionName)
        }
    }
}

private struct EditorStatusBar: View {
    let lines: Int
    let words: Int
    let chars: Int
    let encoding: String
    let eol: String

    var body: some View {
        HStack(spacing: 12) {
            Text("Ln \(lines)")
                .monospacedDigit()
            Text("Words \(words)")
                .monospacedDigit()
            Text("Ch \(chars)")
                .monospacedDigit()
            Spacer(minLength: 8)
            Text(encoding)
            Text(eol)
        }
        .font(.caption.monospaced())
        .foregroundStyle(.secondary)
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .background(.bar)
    }
}

private struct EditorGlassBar: View {
    @Binding var wrapLines: Bool
    let isReadOnly: Bool
    let isClosing: Bool
    let onFind: () -> Void
    let onFormat: () -> Void
    let onLineTools: () -> Void

    var body: some View {
        if #available(iOS 26, *) {
            GlassEffectContainer(spacing: 12) {
                HStack(spacing: 12) {
                    Button(action: onFind) {
                        Label("Find", systemImage: "magnifyingglass")
                    }
                    .buttonStyle(.glass)
                    .disabled(isClosing)

                    Button(action: onLineTools) {
                        Label("Lines", systemImage: "text.alignleft")
                    }
                    .buttonStyle(.glass)
                    .disabled(isReadOnly)

                    Button(action: { wrapLines.toggle() }) {
                        Label(
                            wrapLines ? "Wrap" : "Scroll",
                            systemImage: wrapLines ? "text.word.spacing" : "arrow.left.and.right.text.vertical"
                        )
                    }
                    .buttonStyle(.glass)
                    .disabled(isClosing)

                    Button(action: onFormat) {
                        Label("Encoding", systemImage: "doc.plaintext")
                    }
                    .buttonStyle(.glassProminent)
                    .disabled(isClosing)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .glassEffect(.regular.interactive(), in: .capsule)
            }
        } else {
            HStack(spacing: 12) {
                Button(action: onFind) {
                    Label("Find", systemImage: "magnifyingglass")
                }
                .disabled(isClosing)
                Button(action: onLineTools) {
                    Label("Lines", systemImage: "text.alignleft")
                }
                .disabled(isReadOnly)
                Button(action: { wrapLines.toggle() }) {
                    Label(
                        wrapLines ? "Wrap" : "Scroll",
                        systemImage: wrapLines ? "text.word.spacing" : "arrow.left.and.right.text.vertical"
                    )
                }
                .disabled(isClosing)
                Button(action: onFormat) {
                    Label("Encoding", systemImage: "doc.plaintext")
                }
                .disabled(isClosing)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(.ultraThinMaterial, in: Capsule())
        }
    }
}

private struct OperationProgressIndicator: View {
    let isRunning: Bool

    var body: some View {
        Color.clear
            .frame(width: 24, height: 24)
            .overlay {
                if isRunning {
                    ProgressView()
                        .accessibilityLabel("Operação em andamento")
                }
            }
            .accessibilityHidden(!isRunning)
    }
}

private struct FindReplaceSheet: View {
    let text: String
    let encoding: String
    let eol: String
    let exceptions: [EolException]
    let documentRevision: UInt64
    let loadGeneration: UInt64
    let currentDocumentRevision: @MainActor () -> UInt64
    let currentLoadGeneration: @MainActor () -> UInt64
    let isReadOnly: Bool
    let isBackgroundBusy: Bool
    let runSearch: @MainActor (String, String, Bool, Bool, String, [EolException]) async throws -> SearchResult?
    let runReplace: @MainActor (String, String, String, Bool, Bool, String, String, [EolException]) async throws -> ReplaceResult?
    let onApplyReplace: (String, [EolException], UInt64) -> ReplaceApplyStatus
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var pattern = ""
    @State private var replacement = ""
    @State private var matchCase = false
    @State private var dotMatchesNewline = false
    @State private var matches: [RegexMatch] = []
    @State private var truncated = false
    @State private var hasSearched = false
    @State private var activeTask: Task<Void, Never>?
    @State private var errorMessage: String?

    private var isRunning: Bool {
        activeTask != nil || isBackgroundBusy
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Boost Regex Pattern") {
                    TextField("Regular expression", text: $pattern)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .disabled(isRunning)

                    TextField("Replacement ($1, \\1)", text: $replacement)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .disabled(isReadOnly || isRunning)

                    Toggle("Match case", isOn: $matchCase)
                        .disabled(isRunning)
                    Toggle(". matches newline", isOn: $dotMatchesNewline)
                        .disabled(isRunning)
                }

                if isReadOnly {
                    Section {
                        Text("Lossy documents are read-only; convert to UTF-8 to replace matches.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }

                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }

                Section {
                    Button("Count Matches") {
                        runSearchAction()
                    }
                    .disabled(isRunning)

                    Button("Replace All Matches") {
                        runReplaceAction()
                    }
                    .disabled(isReadOnly || isRunning)
                }

                if !matches.isEmpty {
                    Section("Matches (\(matches.count)\(truncated ? "+" : ""))") {
                        if truncated {
                            Text("Stopped at 10,000 matches limit.")
                                .font(.footnote)
                                .foregroundStyle(.orange)
                        }
                        ForEach(matches.prefix(25)) { match in
                            Text("UTF-16 \(match.utf16Start)..\(match.utf16End)")
                                .font(.caption.monospaced())
                                .monospacedDigit()
                        }
                    }
                } else if hasSearched && errorMessage == nil {
                    Section("Matches (0)") {
                        Text("No matches found.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("Boost Find & Replace")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") {
                        activeTask?.cancel()
                        activeTask = nil
                        dismiss()
                    }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    OperationProgressIndicator(isRunning: isRunning)
                }
                .sharedBackgroundVisibility(.hidden)
            }
            .onChange(of: pattern) {
                activeTask?.cancel()
                activeTask = nil
                matches = []
                truncated = false
                hasSearched = false
                errorMessage = nil
            }
            .onChange(of: replacement) {
                activeTask?.cancel()
                activeTask = nil
                errorMessage = nil
            }
            .onChange(of: matchCase) {
                activeTask?.cancel()
                activeTask = nil
                matches = []
                truncated = false
                hasSearched = false
                errorMessage = nil
            }
            .onChange(of: dotMatchesNewline) {
                activeTask?.cancel()
                activeTask = nil
                matches = []
                truncated = false
                hasSearched = false
                errorMessage = nil
            }
            .onChange(of: documentRevision) {
                activeTask?.cancel()
                activeTask = nil
                matches = []
                truncated = false
                hasSearched = false
                errorMessage = nil
            }
            .onChange(of: loadGeneration) {
                activeTask?.cancel()
                activeTask = nil
                matches = []
                truncated = false
                hasSearched = false
                errorMessage = nil
            }
            .onDisappear {
                activeTask?.cancel()
                activeTask = nil
            }
        }
    }

    private func runSearchAction() {
        guard !isRunning else { return }
        let source = text
        let pat = pattern
        let mc = matchCase
        let dot = dotMatchesNewline
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        let targetGeneration = loadGeneration
        guard targetRevision == currentDocumentRevision(),
              targetGeneration == currentLoadGeneration() else {
            return
        }
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                guard let result = try await runSearch(
                    source,
                    pat,
                    mc,
                    dot,
                    currentEol,
                    currentExceptions
                ) else {
                    guard !Task.isCancelled,
                          targetRevision == currentDocumentRevision(),
                          targetGeneration == currentLoadGeneration() else {
                        return
                    }
                    errorMessage = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled,
                      pat == pattern,
                      mc == matchCase,
                      dot == dotMatchesNewline,
                      targetRevision == currentDocumentRevision(),
                      targetGeneration == currentLoadGeneration() else {
                    return
                }
                matches = result.matches
                truncated = result.truncated
                hasSearched = true
                errorMessage = nil
            } catch {
                guard !Task.isCancelled,
                      targetRevision == currentDocumentRevision(),
                      targetGeneration == currentLoadGeneration() else {
                    return
                }
                hasSearched = false
                errorMessage = error.localizedDescription
            }
        }
    }

    private func runReplaceAction() {
        guard !isReadOnly, !isRunning else { return }
        let source = text
        let pat = pattern
        let rep = replacement
        let mc = matchCase
        let dot = dotMatchesNewline
        let currentEncoding = encoding
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        let targetGeneration = loadGeneration
        guard targetRevision == currentDocumentRevision(),
              targetGeneration == currentLoadGeneration() else {
            errorMessage = "Document changed while Replace All was running; results discarded."
            return
        }
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                guard let result = try await runReplace(
                    source,
                    pat,
                    rep,
                    mc,
                    dot,
                    currentEncoding,
                    currentEol,
                    currentExceptions
                ) else {
                    guard !Task.isCancelled,
                          pat == pattern,
                          rep == replacement,
                          mc == matchCase,
                          dot == dotMatchesNewline,
                          targetRevision == currentDocumentRevision(),
                          targetGeneration == currentLoadGeneration() else {
                        return
                    }
                    errorMessage = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled,
                      pat == pattern,
                      rep == replacement,
                      mc == matchCase,
                      dot == dotMatchesNewline else {
                    return
                }
                guard targetRevision == currentDocumentRevision(),
                      targetGeneration == currentLoadGeneration() else {
                    errorMessage = "Document changed while Replace All was running; results discarded."
                    return
                }
                guard result.count > 0 || result.truncated else {
                    onComplete("Replaced 0 matches.")
                    dismiss()
                    return
                }
                switch onApplyReplace(result.text, result.exceptions, targetRevision) {
                case .applied:
                    errorMessage = nil
                    if result.truncated {
                        onComplete("Replaced \(result.count) match(es); stopped at limit.")
                    } else {
                        onComplete("Replaced \(result.count) match(es).")
                    }
                    dismiss()
                case .unchanged:
                    errorMessage = nil
                    onComplete("Replaced \(result.count) match(es); document unchanged.")
                    dismiss()
                case .staleRevision:
                    errorMessage = "Document changed while Replace All was running; results discarded."
                }
            } catch {
                guard !Task.isCancelled,
                      pat == pattern,
                      rep == replacement,
                      mc == matchCase,
                      dot == dotMatchesNewline,
                      targetRevision == currentDocumentRevision(),
                      targetGeneration == currentLoadGeneration() else {
                    return
                }
                errorMessage = error.localizedDescription
            }
        }
    }
}

private struct FormatSheet: View {
    @Binding var encoding: String
    @Binding var eol: String
    let hasMixedEols: Bool
    let isReadOnly: Bool
    let loadGeneration: UInt64
    let errorMessage: String?
    let onNormalizeEols: () -> Bool
    let onSaveUtf8Copy: () -> Void
    let onConfirmLossyOverwrite: (UInt64) -> Bool

    @Environment(\.dismiss) private var dismiss
    @State private var confirmOverwrite = false
    @State private var confirmOverwriteGeneration: UInt64?

    private var pickerEncodings: [String] {
        TesseraCoreBridge.formatPickerEncodings(including: encoding)
    }

    var body: some View {
        NavigationStack {
            Form {
                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }

                if isReadOnly {
                    Section {
                        Text("This file was lossy-decoded. Save a UTF-8 copy to keep the original intact, or confirm unlocking it for in-place overwrite.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Button("Save UTF-8 Copy…") {
                            onSaveUtf8Copy()
                            dismiss()
                        }
                        Button("Unlock & Allow Overwriting Original", role: .destructive) {
                            confirmOverwriteGeneration = loadGeneration
                            confirmOverwrite = true
                        }
                    }
                }

                Section("Character Encoding") {
                    Picker("Encoding", selection: $encoding) {
                        ForEach(pickerEncodings, id: \.self) { option in
                            Text(option).tag(option)
                        }
                    }
                    .pickerStyle(.inline)
                    .disabled(isReadOnly)
                }

                Section("Line Ending") {
                    Picker("Line Ending", selection: $eol) {
                        ForEach(TesseraCoreBridge.supportedEols, id: \.self) { option in
                            Text(option).tag(option)
                        }
                    }
                    .pickerStyle(.segmented)
                    .disabled(isReadOnly)

                    if !isReadOnly && hasMixedEols {
                        Button("Normalize All Line Breaks to \(eol)") {
                            if onNormalizeEols() {
                                dismiss()
                            }
                        }
                    }
                }
            }
            .confirmationDialog(
                "Unlock Lossy File for Overwriting?",
                isPresented: $confirmOverwrite,
                titleVisibility: .visible
            ) {
                Button("Unlock & Allow Overwriting Original", role: .destructive) {
                    let captured = confirmOverwriteGeneration
                    confirmOverwriteGeneration = nil
                    if let captured, onConfirmLossyOverwrite(captured) {
                        dismiss()
                    }
                }
                Button("Cancel", role: .cancel) {
                    confirmOverwriteGeneration = nil
                }
            } message: {
                Text("Undecodable bytes from the original file were replaced when loading.")
            }
            .navigationTitle("Encoding & EOL")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }
}

private struct LineToolsSheet: View {
    let text: String
    let encoding: String
    let eol: String
    let exceptions: [EolException]
    let documentRevision: UInt64
    let isReadOnly: Bool
    let isBackgroundBusy: Bool
    let runTransform: @MainActor (String, String, String, String, [EolException]) async throws -> TransformResult?
    let onApplyTransform: (String, [EolException], UInt64) -> ReplaceApplyStatus
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var activeTask: Task<Void, Never>?
    @State private var errorMessage: String?

    private var isRunning: Bool {
        activeTask != nil || isBackgroundBusy
    }

    var body: some View {
        NavigationStack {
            List {
                Button("Sort Lines Ascending") {
                    apply("sort_asc", label: "Sorted lines ascending.")
                }
                Button("Sort Lines Descending") {
                    apply("sort_desc", label: "Sorted lines descending.")
                }
                Button("Sort Lines Case-Insensitive") {
                    apply("sort_ci_asc", label: "Sorted lines (case-insensitive).")
                }
                Button("Trim Trailing Whitespace") {
                    apply("trim_trailing", label: "Trimmed trailing spaces and tabs.")
                }
                Button("Remove Consecutive Duplicate Lines") {
                    apply("dedup_consecutive", label: "Removed consecutive duplicates.")
                }
                Button("Remove Blank Lines") {
                    apply("remove_empty", label: "Removed blank lines.")
                }

                if let errorMessage {
                    Text(errorMessage)
                        .foregroundStyle(.red)
                        .font(.footnote)
                }
            }
            .disabled(isReadOnly || isRunning)
            .navigationTitle("Line Operations")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") {
                        activeTask?.cancel()
                        activeTask = nil
                        dismiss()
                    }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    OperationProgressIndicator(isRunning: isRunning)
                }
                .sharedBackgroundVisibility(.hidden)
            }
            .onDisappear {
                activeTask?.cancel()
                activeTask = nil
            }
        }
    }

    private func apply(_ operation: String, label: String) {
        guard !isReadOnly, !isRunning else { return }
        let source = text
        let currentEncoding = encoding
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                guard let result = try await runTransform(
                    source,
                    operation,
                    currentEncoding,
                    currentEol,
                    currentExceptions
                ) else {
                    errorMessage = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled else { return }
                switch onApplyTransform(result.text, result.exceptions, targetRevision) {
                case .applied, .unchanged:
                    errorMessage = nil
                    onComplete(label)
                    dismiss()
                case .staleRevision:
                    errorMessage = "Document changed; transform cancelled."
                }
            } catch {
                guard !Task.isCancelled else { return }
                errorMessage = error.localizedDescription
            }
        }
    }
}
