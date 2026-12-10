import SwiftUI

struct EditorScreen: View {
    let document: TesseraBoundDocument
    let onExportUtf8Copy: () -> Void
    let onSaveAndClose: () -> Void

    @State private var showFindSheet = false
    @State private var showFormatSheet = false
    @State private var showLineToolsSheet = false
    @State private var showLossyUnlockDialog = false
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
        isReadOnly || model.isClosing
    }

    var body: some View {
        VStack(spacing: 0) {
            if isReadOnly {
                LosslessWarningBanner(
                    encoding: model.encoding,
                    onRequestUnlock: {
                        showLossyUnlockDialog = true
                    }
                )
                .disabled(model.isClosing)
            }

            if let errorMessage = model.lastError {
                ErrorBanner(message: errorMessage) {
                    model.lastError = nil
                    model.lastErrorWasLossy = false
                }
            }

            if let statusBanner {
                StatusFeedbackBanner(message: statusBanner) {
                    self.statusBanner = nil
                }
            }

            EditorCanvas(
                text: model.text,
                exceptions: model.exceptions,
                revision: model.revision,
                loadGeneration: model.syncedLoadGeneration,
                wrapLines: wrapLines,
                isReadOnly: isEditingDisabled,
                onApplyUtf16Edit: { location, length, replacement, preserveBreaks, canvasGeneration in
                    document.applyUtf16Edit(
                        location: location,
                        length: length,
                        replacement: replacement,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: canvasGeneration
                    )
                },
                onRestoreSnapshot: { restoredText, restoredExceptions, canvasGeneration in
                    document.restoreSnapshot(
                        text: restoredText,
                        exceptions: restoredExceptions,
                        expectedLoadGeneration: canvasGeneration
                    )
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
        .confirmationDialog(
            "Convert Lossy-Decoded File to UTF-8?",
            isPresented: $showLossyUnlockDialog,
            titleVisibility: .visible
        ) {
            Button("Save UTF-8 Copy…") {
                onExportUtf8Copy()
            }
            Button("Unlock & Allow Overwriting Original", role: .destructive) {
                document.confirmLossyDecodeOverwriteToUtf8()
                statusBanner = "Unlocked for UTF-8 editing; saving will replace the original file."
            }
            Button("Cancel", role: .cancel) {}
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
                isReadOnly: isEditingDisabled,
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
        .sheet(isPresented: $showFormatSheet) {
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
                onNormalizeEols: {
                    _ = document.normalizeLineEndings()
                    statusBanner = "Normalized all line breaks to \(model.eol)."
                },
                onSaveUtf8Copy: onExportUtf8Copy,
                onConfirmLossyOverwrite: {
                    document.confirmLossyDecodeOverwriteToUtf8()
                    statusBanner = "Unlocked for UTF-8 editing; saving will replace the original file."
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
    let exceptions: [EolException]
    let revision: UInt64
    let loadGeneration: UInt64
    let wrapLines: Bool
    let isReadOnly: Bool
    let onApplyUtf16Edit: (Int, Int, String, Bool, UInt64) -> Bool
    let onRestoreSnapshot: (String, [EolException], UInt64) -> Bool
    let onFallbackTextChange: (String, UInt64) -> Void

    var body: some View {
        Group {
            if isReadOnly {
                readOnlyCanvas
            } else {
                TesseraTextView(
                    text: text,
                    exceptions: exceptions,
                    revision: revision,
                    loadGeneration: loadGeneration,
                    wrapLines: wrapLines,
                    isEditable: !isReadOnly,
                    onApplyUtf16Edit: onApplyUtf16Edit,
                    onRestoreSnapshot: onRestoreSnapshot,
                    onFallbackTextChange: onFallbackTextChange
                )
            }
        }
    }

    @ViewBuilder
    private var readOnlyCanvas: some View {
        if wrapLines {
            ScrollView {
                Text(text)
                    .font(.system(.body, design: .monospaced))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
                    .padding(12)
            }
        } else {
            ScrollView([.horizontal, .vertical]) {
                Text(text)
                    .font(.system(.body, design: .monospaced))
                    .frame(minWidth: 960, alignment: .leading)
                    .textSelection(.enabled)
                    .padding(12)
            }
        }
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

private struct TesseraTextView: UIViewRepresentable {
    let text: String
    let exceptions: [EolException]
    let revision: UInt64
    let loadGeneration: UInt64
    let wrapLines: Bool
    let isEditable: Bool
    let onApplyUtf16Edit: (Int, Int, String, Bool, UInt64) -> Bool
    let onRestoreSnapshot: (String, [EolException], UInt64) -> Bool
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
        view.delegate = context.coordinator
        applyWrapConfiguration(to: view, wrapLines: wrapLines)
        view.text = text
        context.coordinator.textView = view
        context.coordinator.syncedRevision = revision
        context.coordinator.syncedLoadGeneration = loadGeneration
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
        if context.coordinator.syncedLoadGeneration != loadGeneration {
            if uiView.markedTextRange != nil {
                uiView.unmarkText()
            }
            uiView.text = text
            let maxLoc = (text as NSString).length
            uiView.selectedRange = NSRange(location: maxLoc, length: 0)
            context.coordinator.syncedLoadGeneration = loadGeneration
            context.coordinator.syncedRevision = revision
            context.coordinator.pendingDelegateSync = false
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
            view.textContainer.size = CGSize(width: 10_000, height: CGFloat.greatestFiniteMagnitude)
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
        var lastWrapLines: Bool = true
        var pendingDelegateSync = false

        init(parent: TesseraTextView) {
            self.parent = parent
        }

        func textView(
            _ textView: UITextView,
            shouldChangeTextIn range: NSRange,
            replacementText text: String
        ) -> Bool {
            let targetGeneration = syncedLoadGeneration
            guard targetGeneration == parent.loadGeneration else {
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
            let priorText = textView.text ?? ""
            let priorSelection = textView.selectedRange
            let priorExceptions = parent.exceptions
            guard parent.onApplyUtf16Edit(
                range.location,
                range.length,
                text,
                preserveBreaks,
                targetGeneration
            ) else {
                return false
            }
            if text.containsCarriageReturnCodeUnit {
                let normalized = text.normalizedToLF
                let normalizedLength = (normalized as NSString).length
                let current = priorText as NSString
                if range.location + range.length <= textView.textStorage.length,
                   range.location + range.length <= current.length {
                    let replacedSubstring = current.substring(with: range)
                    textView.textStorage.replaceCharacters(in: range, with: normalized)
                    textView.selectedRange = NSRange(location: range.location + normalizedLength, length: 0)
                    registerNormalizedPasteUndo(
                        on: textView,
                        targetGeneration: targetGeneration,
                        replacedSubstring: replacedSubstring,
                        normalizedLength: normalizedLength,
                        restoreText: priorText,
                        restoreExceptions: priorExceptions,
                        restoreSelLoc: priorSelection.location,
                        restoreSelLen: priorSelection.length,
                        forwardRangeLoc: range.location,
                        forwardRangeLen: range.length,
                        forwardRawText: text
                    )
                }
                syncedRevision = parent.revision
                pendingDelegateSync = false
                return false
            }
            pendingDelegateSync = true
            return true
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

        private func registerNormalizedPasteUndo(
            on textView: UITextView,
            targetGeneration: UInt64,
            replacedSubstring: String,
            normalizedLength: Int,
            restoreText: String,
            restoreExceptions: [EolException],
            restoreSelLoc: Int,
            restoreSelLen: Int,
            forwardRangeLoc: Int,
            forwardRangeLen: Int,
            forwardRawText: String
        ) {
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.syncedLoadGeneration == targetGeneration,
                          let view = target.textView,
                          target.parent.onRestoreSnapshot(restoreText, restoreExceptions, targetGeneration) else {
                        return
                    }
                    if forwardRangeLoc + normalizedLength <= view.textStorage.length {
                        view.textStorage.replaceCharacters(
                            in: NSRange(location: forwardRangeLoc, length: normalizedLength),
                            with: replacedSubstring
                        )
                    } else {
                        view.textStorage.replaceCharacters(
                            in: NSRange(location: 0, length: view.textStorage.length),
                            with: restoreText
                        )
                    }
                    let maxLoc = (restoreText as NSString).length
                    let safeLoc = min(restoreSelLoc, maxLoc)
                    let safeLen = min(restoreSelLen, maxLoc - safeLoc)
                    view.selectedRange = NSRange(location: safeLoc, length: safeLen)
                    target.syncedRevision = target.parent.revision
                    target.registerNormalizedPasteRedo(
                        on: view,
                        targetGeneration: targetGeneration,
                        replacedSubstring: replacedSubstring,
                        normalizedLength: normalizedLength,
                        restoreText: restoreText,
                        restoreExceptions: restoreExceptions,
                        restoreSelLoc: restoreSelLoc,
                        restoreSelLen: restoreSelLen,
                        forwardRangeLoc: forwardRangeLoc,
                        forwardRangeLen: forwardRangeLen,
                        forwardRawText: forwardRawText
                    )
                }
            }
            textView.undoManager?.setActionName("Paste")
        }

        private func registerNormalizedPasteRedo(
            on textView: UITextView,
            targetGeneration: UInt64,
            replacedSubstring: String,
            normalizedLength: Int,
            restoreText: String,
            restoreExceptions: [EolException],
            restoreSelLoc: Int,
            restoreSelLen: Int,
            forwardRangeLoc: Int,
            forwardRangeLen: Int,
            forwardRawText: String
        ) {
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.syncedLoadGeneration == targetGeneration,
                          let view = target.textView,
                          target.parent.onApplyUtf16Edit(
                              forwardRangeLoc,
                              forwardRangeLen,
                              forwardRawText,
                              true,
                              targetGeneration
                          ) else {
                        return
                    }
                    let normalized = forwardRawText.normalizedToLF
                    if forwardRangeLoc + forwardRangeLen <= view.textStorage.length {
                        view.textStorage.replaceCharacters(
                            in: NSRange(location: forwardRangeLoc, length: forwardRangeLen),
                            with: normalized
                        )
                        view.selectedRange = NSRange(
                            location: forwardRangeLoc + normalizedLength,
                            length: 0
                        )
                    }
                    target.syncedRevision = target.parent.revision
                    target.registerNormalizedPasteUndo(
                        on: view,
                        targetGeneration: targetGeneration,
                        replacedSubstring: replacedSubstring,
                        normalizedLength: normalizedLength,
                        restoreText: restoreText,
                        restoreExceptions: restoreExceptions,
                        restoreSelLoc: restoreSelLoc,
                        restoreSelLen: restoreSelLen,
                        forwardRangeLoc: forwardRangeLoc,
                        forwardRangeLen: forwardRangeLen,
                        forwardRawText: forwardRawText
                    )
                }
            }
            textView.undoManager?.setActionName("Paste")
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

private struct FindReplaceSheet: View {
    let text: String
    let encoding: String
    let eol: String
    let exceptions: [EolException]
    let documentRevision: UInt64
    let isReadOnly: Bool
    let onApplyReplace: (String, [EolException], UInt64) -> ReplaceApplyStatus
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var pattern = ""
    @State private var replacement = ""
    @State private var matchCase = false
    @State private var dotMatchesNewline = false
    @State private var matches: [RegexMatch] = []
    @State private var truncated = false
    @State private var activeTask: Task<Void, Never>?
    @State private var errorMessage: String?

    private var isRunning: Bool {
        activeTask != nil
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Boost Regex Pattern") {
                    TextField("Regular expression", text: $pattern)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)

                    TextField("Replacement ($1, \\1)", text: $replacement)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .disabled(isReadOnly)

                    Toggle("Match case", isOn: $matchCase)
                    Toggle(". matches newline", isOn: $dotMatchesNewline)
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
                        runSearch()
                    }
                    .disabled(isRunning)

                    Button("Replace All Matches") {
                        runReplace()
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
            }
            .onDisappear {
                activeTask?.cancel()
                activeTask = nil
            }
        }
    }

    private func runSearch() {
        let source = text
        let pat = pattern
        let mc = matchCase
        let dot = dotMatchesNewline
        let currentEol = eol
        let currentExceptions = exceptions
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    try TesseraCoreBridge.regexSearch(
                        text: source,
                        pattern: pat,
                        matchCase: mc,
                        dotMatchesNewline: dot,
                        eol: currentEol,
                        exceptions: currentExceptions
                    )
                }.value
                guard !Task.isCancelled else { return }
                matches = result.matches
                truncated = result.truncated
                errorMessage = nil
            } catch {
                guard !Task.isCancelled else { return }
                errorMessage = error.localizedDescription
            }
        }
    }

    private func runReplace() {
        guard !isReadOnly else { return }
        let source = text
        let pat = pattern
        let rep = replacement
        let mc = matchCase
        let dot = dotMatchesNewline
        let currentEncoding = encoding
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                let result = try await Task.detached(priority: .userInitiated) {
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
                }.value
                guard !Task.isCancelled else { return }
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
                guard !Task.isCancelled else { return }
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
    let onNormalizeEols: () -> Void
    let onSaveUtf8Copy: () -> Void
    let onConfirmLossyOverwrite: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var confirmOverwrite = false

    private var pickerEncodings: [String] {
        TesseraCoreBridge.formatPickerEncodings(including: encoding)
    }

    var body: some View {
        NavigationStack {
            Form {
                if isReadOnly {
                    Section {
                        Text("This file was lossy-decoded. Save a UTF-8 copy to keep the original intact, or confirm unlocking it for in-place overwrite.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Button("Save UTF-8 Copy…") {
                            dismiss()
                            onSaveUtf8Copy()
                        }
                        Button("Unlock & Allow Overwriting Original", role: .destructive) {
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
                            onNormalizeEols()
                            dismiss()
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
                    onConfirmLossyOverwrite()
                    dismiss()
                }
                Button("Cancel", role: .cancel) {}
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
    let onApplyTransform: (String, [EolException], UInt64) -> ReplaceApplyStatus
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var activeTask: Task<Void, Never>?
    @State private var errorMessage: String?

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
            .disabled(isReadOnly || activeTask != nil)
            .navigationTitle("Line Operations")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") {
                        activeTask?.cancel()
                        dismiss()
                    }
                }
            }
            .onDisappear {
                activeTask?.cancel()
            }
        }
    }

    private func apply(_ operation: String, label: String) {
        guard !isReadOnly else { return }
        let source = text
        let currentEncoding = encoding
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        activeTask?.cancel()
        activeTask = Task {
            defer { activeTask = nil }
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    try TesseraCoreBridge.transformLines(
                        text: source,
                        operation: operation,
                        encoding: currentEncoding,
                        eol: currentEol,
                        exceptions: currentExceptions
                    )
                }.value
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
