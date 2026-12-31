import SwiftUI
import UIKit

struct EditorScreen: View {
    let document: TesseraBoundDocument
    let onExportUtf8Copy: () -> Void
    let onSaveAndClose: () -> Void

    @State private var showFindBar = false
    @State private var showFindReplaceField = false
    @State private var showAllMatchesSheet = false
    @State private var showInspector = false
    @State private var showGoToLineAlert = false
    @State private var goToLineInput = ""
    @State private var showLossyUnlockDialog = false
    @State private var pendingExportAfterInspectorDismiss = false
    @State private var lossyConsentGeneration: UInt64?

    @State private var wrapLines = true
    @State private var showLineNumbers = true
    @State private var fontScaleStep = 0
    @State private var statusBanner: String?
    @State private var statusBannerSequence = 0
    @State private var persistentBannerHeight: CGFloat = 0
    @State private var stats = TextStats(lines: 1, words: 0, chars: 0, bytes: 0)
    @State private var cursorLine = 1
    @State private var cursorColumn = 1
    @State private var canUndo = false
    @State private var canRedo = false
    @State private var saveFeedbackTrigger = 0
    @State private var saveFailureTrigger = 0
    @State private var isSaving = false
    @State private var showSaveError = false
    @State private var editConfirmation = 0
    @State private var replacementTaskID: UUID?

    // Inline Boost Find & Replace state
    @State private var findPattern = ""
    @State private var findReplacement = ""
    @State private var findMatchCase = false
    @State private var findDotMatchesNewline = false
    @State private var findMatches: [RegexMatch] = []
    @State private var findTruncated = false
    @State private var currentMatchIndex = 0
    @State private var findError: String?
    @State private var activeFindTask: Task<Void, Never>?
    @State private var activeFindTaskID = UUID()
    @State private var scrollRequest: TextRangeScrollRequest?
    @State private var scrollRequestSeq: UInt64 = 0
    @State private var textViewBox = WeakTextViewBox()

    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    private var model: TesseraDocumentModel {
        document.model
    }

    private var documentTitle: String {
        document.fileURL.lastPathComponent
    }

    private var isLossyLocked: Bool {
        !model.lossless
    }

    private var isEditingDisabled: Bool {
        isLossyLocked || model.isClosing || model.isDocumentEditingDisabled
    }

    private var matchHighlightRanges: [NSRange] {
        guard showFindBar else { return [] }
        return findMatches.map {
            NSRange(location: $0.utf16Start, length: max(0, $0.utf16End - $0.utf16Start))
        }
    }

    private var activeMatchRange: NSRange? {
        guard showFindBar, findMatches.indices.contains(currentMatchIndex) else { return nil }
        let m = findMatches[currentMatchIndex]
        return NSRange(location: m.utf16Start, length: max(0, m.utf16End - m.utf16Start))
    }

    var body: some View {
        VStack(spacing: 0) {
            if showFindBar {
                InlineFindBar(
                    pattern: $findPattern,
                    replacement: $findReplacement,
                    matchCase: $findMatchCase,
                    dotMatchesNewline: $findDotMatchesNewline,
                    showReplaceRow: $showFindReplaceField,
                    matches: findMatches,
                    currentMatchIndex: currentMatchIndex,
                    truncated: findTruncated,
                    isRunning: activeFindTask != nil || model.isBackgroundOperationRunning,
                    isReplacing: activeFindTask != nil && replacementTaskID == activeFindTaskID,
                    isReadOnly: isEditingDisabled,
                    onFindMatches: { runInlineSearch() },
                    onPreviousMatch: { stepMatch(delta: -1) },
                    onNextMatch: { stepMatch(delta: 1) },
                    onReplaceAll: { runInlineReplaceAll() },
                    onOpenAllMatches: { showAllMatchesSheet = true },
                    onClose: { closeFindBar() }
                )
            }

            TesseraTextView(
                text: model.text,
                revision: model.revision,
                loadGeneration: model.syncedLoadGeneration,
                eolEpoch: model.eolEpoch,
                latestBulkEdit: model.latestBulkEdit,
                wrapLines: wrapLines,
                isEditable: !isEditingDisabled,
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
                },
                showLineNumbers: showLineNumbers,
                fontScaleStep: fontScaleStep,
                matchHighlights: matchHighlightRanges,
                activeMatchRange: activeMatchRange,
                scrollToRangeRequest: scrollRequest,
                topOverlayInset: persistentBannerHeight,
                onCursorChange: { line, column in
                    cursorLine = line
                    cursorColumn = column
                },
                onUndoStateChange: { undoAvailable, redoAvailable in
                    canUndo = undoAvailable
                    canRedo = redoAvailable
                },
                onTextViewReady: { tv in
                    textViewBox.textView = tv
                }
            )
            .background(TesseraTheme.canvas)
            .overlay(alignment: .top) {
                editorBanners
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            EditorTelemetryBar(
                cursorLine: cursorLine,
                cursorColumn: cursorColumn,
                stats: stats,
                encoding: model.encoding,
                eol: model.eol,
                hasMixedEols: !model.exceptions.isEmpty,
                wrapLines: $wrapLines,
                showLineNumbers: $showLineNumbers,
                isClosing: model.isClosing,
                onOpenInspector: { showInspector = true },
                onOpenGoToLine: {
                    goToLineInput = "\(cursorLine)"
                    showGoToLineAlert = true
                }
            )
        }
        .inspector(isPresented: $showInspector) {
            inspectorContent
                .inspectorColumnWidth(min: 280, ideal: 320, max: 380)
        }
        .background {
            keyboardShortcutBridges
        }
        .task(id: model.revision) {
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let snapshot = model.text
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
        .onChange(of: showInspector) { _, presented in
            if !presented && pendingExportAfterInspectorDismiss {
                pendingExportAfterInspectorDismiss = false
                onExportUtf8Copy()
            }
        }
        .onChange(of: findPattern) { resetSearchMatches() }
        .onChange(of: findMatchCase) { resetSearchMatches() }
        .onChange(of: findDotMatchesNewline) { resetSearchMatches() }
        .onChange(of: model.revision) { resetSearchMatches() }
        .onChange(of: model.syncedLoadGeneration) { resetSearchMatches() }
        .onChange(of: model.issue?.message) { _, message in
            if message != nil { statusBanner = nil }
        }
        .onDisappear {
            activeFindTask?.cancel()
            activeFindTask = nil
        }
        .onChange(of: findError) { _, message in
            if let message {
                AccessibilityNotification.Announcement(message).post()
            }
        }
        .sensoryFeedback(.success, trigger: saveFeedbackTrigger)
        .sensoryFeedback(.impact(weight: .light), trigger: editConfirmation)
        .sensoryFeedback(.error, trigger: saveFailureTrigger)
        .alert("Couldn’t Save Document", isPresented: $showSaveError) {
            Button("Try Again") { saveNow() }
            Button("Cancel", role: .cancel) {}
        }
        .navigationTitle(documentTitle)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                ControlGroup {
                    Button("Undo", systemImage: "arrow.uturn.backward") {
                        textViewBox.textView?.undoManager?.undo()
                    }
                    .disabled(!canUndo || isEditingDisabled)

                    Button("Redo", systemImage: "arrow.uturn.forward") {
                        textViewBox.textView?.undoManager?.redo()
                    }
                    .disabled(!canRedo || isEditingDisabled)
                } label: {
                    // iPhone collapses the group into one menu button, blank without this label.
                    Label("Undo and Redo", systemImage: "arrow.uturn.backward")
                }
                .labelStyle(.iconOnly)
            }

            ToolbarItem(placement: .principal) {
                VStack(spacing: 1) {
                    Text(documentTitle)
                        .font(.headline)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    HStack(spacing: 4) {
                        Text(model.encoding)
                        Text("•")
                        Text(model.exceptions.isEmpty ? model.eol : "\(model.eol) (Mixed)")
                            .foregroundStyle(model.exceptions.isEmpty ? Color.secondary : TesseraTheme.amberWarning)
                    }
                    .font(.caption2.monospaced())
                    .lineLimit(1)
                    .foregroundStyle(.secondary)
                }
            }

            ToolbarItemGroup(placement: .primaryAction) {
                Button("Find", systemImage: "magnifyingglass") {
                    if showFindBar {
                        closeFindBar()
                    } else {
                        showFindBar = true
                    }
                }
                .labelStyle(.iconOnly)

                Button("Inspector", systemImage: "sidebar.right") {
                    showInspector.toggle()
                }
                .labelStyle(.iconOnly)

                Menu("Editor Tools", systemImage: "ellipsis.circle") {
                    Button("Find & Replace…", systemImage: "text.magnifyingglass") {
                        showFindBar = true
                        showFindReplaceField = true
                    }
                    Button("Go to Line…", systemImage: "arrow.right.to.line") {
                        goToLineInput = "\(cursorLine)"
                        showGoToLineAlert = true
                    }
                    Divider()
                    Toggle("Line Numbers", systemImage: "list.number", isOn: $showLineNumbers)
                    Toggle("Word Wrap", systemImage: "text.word.spacing", isOn: $wrapLines)
                    Menu("Text Size", systemImage: "textformat.size") {
                        Button("Larger Text", systemImage: "plus.magnifyingglass") {
                            fontScaleStep = min(6, fontScaleStep + 1)
                        }
                        Button("Smaller Text", systemImage: "minus.magnifyingglass") {
                            fontScaleStep = max(-3, fontScaleStep - 1)
                        }
                        Button("Reset Size", systemImage: "arrow.counterclockwise") {
                            fontScaleStep = 0
                        }
                    }
                    Divider()
                    Button("Save Now", systemImage: "square.and.arrow.down") {
                        saveNow()
                    }
                    .disabled(isEditingDisabled || isSaving)
                    Button("Save UTF-8 Copy…", systemImage: "square.and.arrow.up.on.square") {
                        onExportUtf8Copy()
                    }
                }
                .labelStyle(.iconOnly)
            }

            ToolbarItem(placement: .confirmationAction) {
                Button(action: onSaveAndClose) {
                    // The spinner takes the label's place, so the toolbar keeps its layout.
                    Text("Done")
                        .delayedProgress(model.isClosing || isSaving)
                }
                .disabled(model.isClosing || isSaving)
                .accessibilityLabel(model.isClosing ? "Saving and closing" : (isSaving ? "Saving" : "Done"))
            }
        }
        .sheet(isPresented: $showAllMatchesSheet) {
            FindMatchesSheet(
                text: model.text,
                pattern: findPattern,
                matches: findMatches,
                truncated: findTruncated,
                onSelectMatch: { match, index in
                    currentMatchIndex = index
                    requestScroll(to: NSRange(location: match.utf16Start, length: max(0, match.utf16End - match.utf16Start)))
                }
            )
        }
        .alert("Go to Line", isPresented: $showGoToLineAlert) {
            TextField("Line number (1–\(max(1, stats.lines)))", text: $goToLineInput)
                .keyboardType(.numberPad)
            Button("Jump") {
                if let target = Int(goToLineInput.trimmingCharacters(in: .whitespaces)), target >= 1 {
                    jumpToLine(target)
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Enter a line number between 1 and \(max(1, stats.lines)).")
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
                    showStatus("Unlocked for UTF-8 editing; saving will replace the original file.")
                }
            }
            Button("Cancel", role: .cancel) {
                lossyConsentGeneration = nil
            }
        } message: {
            Text("Saving a lossy-decoded \(model.encoding) file in place can permanently replace undecodable bytes.")
        }
    }

    // Floats over the top of the text view, so a banner arriving mid-edit never reflows the text.
    // Banners that stay until dismissed reserve their height as top content inset; the find error
    // and the status message clear themselves and only overlay.
    private var editorBanners: some View {
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                if isLossyLocked {
                    LosslessWarningBanner(
                        encoding: model.encoding,
                        onRequestUnlock: {
                            lossyConsentGeneration = model.syncedLoadGeneration
                            showLossyUnlockDialog = true
                        }
                    )
                    .disabled(model.isClosing || model.isDocumentEditingDisabled)
                }
                if let issue = model.issue {
                    ErrorBanner(message: issue.message) {
                        model.issue = nil
                    }
                }
            }
            .onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { height in
                persistentBannerHeight = height
            }

            if showFindBar, let findError {
                FindErrorBanner(message: findError)
            }
            if model.issue == nil, let statusBanner {
                StatusFeedbackBanner(message: statusBanner) {
                    self.statusBanner = nil
                }
                .id(statusBannerSequence)
            }
        }
    }

    private func showStatus(_ message: String) {
        guard model.issue == nil else {
            AccessibilityNotification.Announcement(message).post()
            return
        }
        statusBanner = message
        statusBannerSequence &+= 1
    }

    private var inspectorContent: some View {
        DocumentInspectorView(
            encoding: Binding(
                get: { model.encoding },
                set: { _ = document.updateEncoding($0) }
            ),
            eol: Binding(
                get: { model.eol },
                set: { _ = document.updateEol($0) }
            ),
            stats: stats,
            text: model.text,
            exceptions: model.exceptions,
            documentRevision: model.revision,
            hasMixedEols: !model.exceptions.isEmpty,
            isLossyLocked: isLossyLocked,
            isUnlockDisabled: model.isClosing || model.isDocumentEditingDisabled,
            isReadOnly: isEditingDisabled,
            loadGeneration: model.syncedLoadGeneration,
            isBackgroundBusy: model.isBackgroundOperationRunning,
            errorMessage: model.issue?.message,
            wrapLines: $wrapLines,
            showLineNumbers: $showLineNumbers,
            fontScaleStep: $fontScaleStep,
            onNormalizeEols: {
                guard document.normalizeLineEndings() else {
                    return false
                }
                showStatus("Normalized all line breaks to \(model.eol).")
                return true
            },
            onSaveUtf8Copy: {
                pendingExportAfterInspectorDismiss = true
            },
            onConfirmLossyOverwrite: { consentedGen in
                guard document.confirmLossyDecodeOverwriteToUtf8(expectedLoadGeneration: consentedGen) else {
                    return false
                }
                showStatus("Unlocked for UTF-8 editing; saving will replace the original file.")
                return true
            },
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
                showStatus(message)
            },
            onDismiss: {
                showInspector = false
            }
        )
    }

    // Hidden iPadOS / hardware keyboard shortcuts
    private var keyboardShortcutBridges: some View {
        ZStack {
            Button("Find") {
                showFindBar = true
            }
            .keyboardShortcut("f", modifiers: .command)

            Button("Find and Replace") {
                showFindBar = true
                showFindReplaceField = true
            }
            .keyboardShortcut("f", modifiers: [.command, .option])

            Button("Go to Line") {
                goToLineInput = "\(cursorLine)"
                showGoToLineAlert = true
            }
            .keyboardShortcut("l", modifiers: .command)

            Button("Inspector") {
                showInspector.toggle()
            }
            .keyboardShortcut("i", modifiers: [.command, .option])

            Button("Save") {
                saveNow()
            }
            .keyboardShortcut("s", modifiers: .command)

            Button("Increase Text Size") {
                fontScaleStep = min(6, fontScaleStep + 1)
            }
            .keyboardShortcut("=", modifiers: .command)

            Button("Decrease Text Size") {
                fontScaleStep = max(-3, fontScaleStep - 1)
            }
            .keyboardShortcut("-", modifiers: .command)

            Button("Close Document", action: onSaveAndClose)
                .keyboardShortcut("w", modifiers: .command)
                .disabled(isSaving)
        }
        .opacity(0)
        .frame(width: 0, height: 0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .disabled(model.isClosing)
    }

    private struct SendableDocumentBox: @unchecked Sendable {
        let value: TesseraBoundDocument
    }

    @MainActor
    private func saveNow() {
        guard !isEditingDisabled, !isSaving else { return }
        statusBanner = nil
        isSaving = true
        let box = SendableDocumentBox(value: document)
        Task { @MainActor in
            defer { isSaving = false }
            let doc = box.value
            let ok = await doc.save(to: doc.fileURL, for: .forOverwriting)
            doc.syncFromState()
            if ok {
                saveFeedbackTrigger += 1
                showStatus("Saved.")
            } else {
                saveFailureTrigger += 1
                if model.issue == nil { showSaveError = true }
            }
        }
    }

    private func jumpToLine(_ lineNumber: Int) {
        let ns = model.text as NSString
        var currentLine = 1
        var loc = 0
        while loc < ns.length && currentLine < lineNumber {
            if ns.character(at: loc) == 0x000A {
                currentLine += 1
            }
            loc += 1
        }
        requestScroll(to: NSRange(location: loc, length: 0))
    }

    private func requestScroll(to range: NSRange) {
        scrollRequestSeq &+= 1
        scrollRequest = TextRangeScrollRequest(id: scrollRequestSeq, range: range)
    }

    private func closeFindBar() {
        activeFindTask?.cancel()
        activeFindTask = nil
        findError = nil
        showFindBar = false
    }

    private func resetSearchMatches() {
        // A replacement must finish its revision check and explain a discarded result.
        if replacementTaskID != activeFindTaskID {
            activeFindTask?.cancel()
            activeFindTask = nil
        }
        findMatches = []
        findTruncated = false
        currentMatchIndex = 0
        findError = nil
    }

    private func stepMatch(delta: Int) {
        guard !findMatches.isEmpty else { return }
        let count = findMatches.count
        currentMatchIndex = ((currentMatchIndex + delta) % count + count) % count
        let m = findMatches[currentMatchIndex]
        requestScroll(to: NSRange(location: m.utf16Start, length: max(0, m.utf16End - m.utf16Start)))
    }

    private func runInlineSearch() {
        guard !findPattern.isEmpty else { return }
        guard activeFindTask == nil, !model.isBackgroundOperationRunning else {
            findError = "Previous document operation is still finishing."
            return
        }
        let source = model.text
        let pat = findPattern
        let mc = findMatchCase
        let dot = findDotMatchesNewline
        let currentEol = model.eol
        let currentExceptions = model.exceptions
        let targetRevision = model.revision
        let targetGeneration = model.syncedLoadGeneration

        let taskID = UUID()
        activeFindTaskID = taskID
        activeFindTask = Task {
            defer {
                if activeFindTaskID == taskID {
                    activeFindTask = nil
                }
            }
            do {
                guard let result = try await document.runBoundedBackgroundOperation({
                    try TesseraCoreBridge.regexSearch(
                        text: source,
                        pattern: pat,
                        matchCase: mc,
                        dotMatchesNewline: dot,
                        eol: currentEol,
                        exceptions: currentExceptions
                    )
                }) else {
                    findError = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled,
                      pat == findPattern,
                      mc == findMatchCase,
                      dot == findDotMatchesNewline,
                      targetRevision == model.revision,
                      targetGeneration == model.syncedLoadGeneration else {
                    return
                }
                findMatches = result.matches
                findTruncated = result.truncated
                currentMatchIndex = 0
                findError = nil
                if let first = result.matches.first {
                    requestScroll(to: NSRange(location: first.utf16Start, length: max(0, first.utf16End - first.utf16Start)))
                }
            } catch {
                guard !Task.isCancelled,
                      pat == findPattern,
                      mc == findMatchCase,
                      dot == findDotMatchesNewline,
                      targetRevision == model.revision,
                      targetGeneration == model.syncedLoadGeneration else {
                    return
                }
                findError = error.localizedDescription
            }
        }
    }

    private func runInlineReplaceAll() {
        guard !isEditingDisabled, !findPattern.isEmpty, activeFindTask == nil,
              !model.isBackgroundOperationRunning else { return }
        findError = nil
        let source = model.text
        let pat = findPattern
        let rep = findReplacement
        let mc = findMatchCase
        let dot = findDotMatchesNewline
        let currentEncoding = model.encoding
        let currentEol = model.eol
        let currentExceptions = model.exceptions
        let targetRevision = model.revision
        let targetGeneration = model.syncedLoadGeneration

        let taskID = UUID()
        replacementTaskID = taskID
        activeFindTaskID = taskID
        activeFindTask = Task {
            defer {
                if activeFindTaskID == taskID {
                    activeFindTask = nil
                }
            }
            do {
                guard let result = try await document.runBoundedBackgroundOperation({
                    try TesseraCoreBridge.regexReplaceAll(
                        text: source,
                        pattern: pat,
                        replacement: rep,
                        matchCase: mc,
                        dotMatchesNewline: dot,
                        encoding: currentEncoding,
                        eol: currentEol,
                        exceptions: currentExceptions
                    )
                }) else {
                    findError = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled else { return }
                guard pat == findPattern,
                      rep == findReplacement,
                      mc == findMatchCase,
                      dot == findDotMatchesNewline,
                      targetRevision == model.revision,
                      targetGeneration == model.syncedLoadGeneration else {
                    findError = "Document changed while Replace All was running; results discarded."
                    return
                }
                guard result.count > 0 || result.truncated else {
                    findError = nil
                    showStatus("Replaced 0 matches.")
                    return
                }
                switch document.applyReplaceAll(
                    text: result.text,
                    exceptions: result.exceptions,
                    expectedRevision: targetRevision
                ) {
                case .applied:
                    editConfirmation &+= 1
                    findMatches = []
                    findError = nil
                    showStatus(
                        result.truncated
                            ? "Replaced \(result.count) match(es); stopped at limit."
                            : "Replaced \(result.count) match(es)."
                    )
                case .unchanged:
                    findMatches = []
                    findError = nil
                    showStatus("Replaced \(result.count) match(es); document unchanged.")
                case .staleRevision:
                    findError = "Document changed while Replace All was running; results discarded."
                }
            } catch {
                guard !Task.isCancelled,
                      pat == findPattern,
                      rep == findReplacement,
                      mc == findMatchCase,
                      dot == findDotMatchesNewline,
                      targetRevision == model.revision,
                      targetGeneration == model.syncedLoadGeneration else {
                    return
                }
                findError = error.localizedDescription
            }
        }
    }
}

@MainActor
private final class WeakTextViewBox {
    weak var textView: UITextView?
}
