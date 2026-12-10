import SwiftUI

struct EditorScreen: View {
    let document: TesseraBoundDocument
    let onSaveAndClose: () -> Void

    @State private var showFindSheet = false
    @State private var showFormatSheet = false
    @State private var showLineToolsSheet = false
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

    var body: some View {
        VStack(spacing: 0) {
            if isReadOnly {
                LosslessWarningBanner(
                    encoding: model.encoding,
                    onConvertToUtf8: {
                        document.convertToUtf8()
                        statusBanner = "Converted document format to lossless UTF-8."
                    }
                )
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
                text: Binding(
                    get: { model.text },
                    set: { _ = document.updateText($0) }
                ),
                wrapLines: wrapLines,
                isReadOnly: isReadOnly
            )

            EditorStatusBar(
                lines: stats.lines,
                words: stats.words,
                chars: stats.chars,
                encoding: model.encoding,
                eol: model.eol
            )
        }
        .task(id: model.text) {
            let snapshot = model.text
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let computed = await Task.detached(priority: .utility) {
                TesseraCoreBridge.stats(for: snapshot)
            }.value
            guard !Task.isCancelled else { return }
            stats = computed
        }
        .safeAreaInset(edge: .bottom) {
            EditorGlassBar(
                wrapLines: $wrapLines,
                isReadOnly: isReadOnly,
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
            }
        }
        .sheet(isPresented: $showFindSheet) {
            FindReplaceSheet(
                text: model.text,
                exceptions: model.exceptions,
                isReadOnly: isReadOnly,
                onApplyReplace: { updatedText, updatedExceptions in
                    _ = document.applyReplaceAll(text: updatedText, exceptions: updatedExceptions)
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
                isReadOnly: isReadOnly,
                onNormalizeEols: {
                    _ = document.normalizeLineEndings()
                    statusBanner = "Normalized all line breaks to \(model.eol)."
                },
                onConvertToUtf8: {
                    document.convertToUtf8()
                    statusBanner = "Converted document format to lossless UTF-8."
                }
            )
        }
        .sheet(isPresented: $showLineToolsSheet) {
            LineToolsSheet(
                text: Binding(
                    get: { model.text },
                    set: { _ = document.updateText($0) }
                ),
                isReadOnly: isReadOnly,
                onComplete: { message in
                    statusBanner = message
                }
            )
        }
    }
}

private struct LosslessWarningBanner: View {
    let encoding: String
    let onConvertToUtf8: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text("Lossy decode (\(encoding)); read-only until converted.")
                .font(.footnote)
                .lineLimit(2)
            Spacer(minLength: 4)
            Button("Convert to UTF-8", action: onConvertToUtf8)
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
    @Binding var text: String
    let wrapLines: Bool
    let isReadOnly: Bool

    var body: some View {
        Group {
            if isReadOnly {
                readOnlyCanvas
            } else if wrapLines {
                TextEditor(text: $text)
                    .font(.system(.body, design: .monospaced))
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .padding(.horizontal, 8)
            } else {
                ScrollView(.horizontal) {
                    TextEditor(text: $text)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .frame(minWidth: 960, maxHeight: .infinity)
                        .padding(.horizontal, 8)
                }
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

                    Button(action: onFormat) {
                        Label("Encoding", systemImage: "doc.plaintext")
                    }
                    .buttonStyle(.glassProminent)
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
                Button(action: onFormat) {
                    Label("Encoding", systemImage: "doc.plaintext")
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(.ultraThinMaterial, in: Capsule())
        }
    }
}

private struct FindReplaceSheet: View {
    let text: String
    let exceptions: [EolException]
    let isReadOnly: Bool
    let onApplyReplace: (String, [EolException]) -> Void
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var pattern = ""
    @State private var replacement = ""
    @State private var matchCase = false
    @State private var dotMatchesNewline = false
    @State private var matches: [RegexMatch] = []
    @State private var truncated = false
    @State private var isRunning = false
    @State private var errorMessage: String?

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
                    Button("Close") { dismiss() }
                }
            }
        }
    }

    private func runSearch() {
        let source = text
        let pat = pattern
        let mc = matchCase
        let dot = dotMatchesNewline
        isRunning = true
        Task {
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    try TesseraCoreBridge.regexSearch(
                        text: source,
                        pattern: pat,
                        matchCase: mc,
                        dotMatchesNewline: dot
                    )
                }.value
                matches = result.matches
                truncated = result.truncated
                errorMessage = nil
            } catch {
                errorMessage = error.localizedDescription
            }
            isRunning = false
        }
    }

    private func runReplace() {
        guard !isReadOnly else { return }
        let source = text
        let pat = pattern
        let rep = replacement
        let mc = matchCase
        let dot = dotMatchesNewline
        let currentExceptions = exceptions
        isRunning = true
        Task {
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    try TesseraCoreBridge.regexReplaceAll(
                        text: source,
                        pattern: pat,
                        replacement: rep,
                        matchCase: mc,
                        dotMatchesNewline: dot,
                        exceptions: currentExceptions
                    )
                }.value
                onApplyReplace(result.text, result.exceptions)
                errorMessage = nil
                if result.truncated {
                    onComplete("Replaced \(result.count) match(es); stopped at limit.")
                } else {
                    onComplete("Replaced \(result.count) match(es).")
                }
                dismiss()
            } catch {
                errorMessage = error.localizedDescription
            }
            isRunning = false
        }
    }
}

private struct FormatSheet: View {
    @Binding var encoding: String
    @Binding var eol: String
    let hasMixedEols: Bool
    let isReadOnly: Bool
    let onNormalizeEols: () -> Void
    let onConvertToUtf8: () -> Void

    @Environment(\.dismiss) private var dismiss

    private var pickerEncodings: [String] {
        TesseraCoreBridge.formatPickerEncodings(including: encoding)
    }

    var body: some View {
        NavigationStack {
            Form {
                if isReadOnly {
                    Section {
                        Text("This file was lossy-decoded. Convert to UTF-8 to enable editing and format changes.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Button("Convert to UTF-8 (Enable Editing)") {
                            onConvertToUtf8()
                            dismiss()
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
    @Binding var text: String
    let isReadOnly: Bool
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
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
            .disabled(isReadOnly)
            .navigationTitle("Line Operations")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
            }
        }
    }

    private func apply(_ operation: String, label: String) {
        guard !isReadOnly else { return }
        do {
            text = try TesseraCoreBridge.transformLines(text: text, operation: operation)
            errorMessage = nil
            onComplete(label)
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
