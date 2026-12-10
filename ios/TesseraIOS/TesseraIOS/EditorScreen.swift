import SwiftUI

struct EditorScreen: View {
    @Binding var document: TesseraTextDocument
    let fileURL: URL?

    @State private var showFindSheet = false
    @State private var showFormatSheet = false
    @State private var showLineToolsSheet = false
    @State private var wrapLines = true
    @State private var statusBanner: String?

    private var documentTitle: String {
        fileURL?.lastPathComponent ?? "Untitled"
    }

    var body: some View {
        let stats = TesseraCoreBridge.stats(for: document.text)

        VStack(spacing: 0) {
            if !document.lossless {
                LosslessWarningBanner(
                    encoding: document.encoding,
                    onConvertToUtf8: {
                        document.convertToUtf8()
                        statusBanner = "Converted document format to lossless UTF-8."
                    }
                )
            }

            if let statusBanner {
                StatusFeedbackBanner(message: statusBanner) {
                    self.statusBanner = nil
                }
            }

            EditorCanvas(text: $document.text, wrapLines: wrapLines)

            EditorStatusBar(
                lines: stats.lines,
                words: stats.words,
                chars: stats.chars,
                encoding: document.encoding,
                eol: document.eol
            )
        }
        .safeAreaInset(edge: .bottom) {
            EditorGlassBar(
                wrapLines: $wrapLines,
                onFind: { showFindSheet = true },
                onFormat: { showFormatSheet = true },
                onLineTools: { showLineToolsSheet = true }
            )
            .padding(.horizontal)
            .padding(.bottom, 6)
        }
        .navigationTitle(documentTitle)
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $showFindSheet) {
            FindReplaceSheet(
                text: $document.text,
                onComplete: { message in
                    statusBanner = message
                }
            )
        }
        .sheet(isPresented: $showFormatSheet) {
            FormatSheet(
                encoding: $document.encoding,
                eol: $document.eol
            )
        }
        .sheet(isPresented: $showLineToolsSheet) {
            LineToolsSheet(
                text: $document.text,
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

    var body: some View {
        Group {
            if wrapLines {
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
    @Binding var text: String
    let onComplete: (String) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var pattern = ""
    @State private var replacement = ""
    @State private var matchCase = false
    @State private var dotMatchesNewline = false
    @State private var matches: [RegexMatch] = []
    @State private var truncated = false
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

                    Toggle("Match case", isOn: $matchCase)
                    Toggle(". matches newline", isOn: $dotMatchesNewline)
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
                    Button("Replace All Matches") {
                        runReplace()
                    }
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
        do {
            let result = try TesseraCoreBridge.regexSearch(
                text: text,
                pattern: pattern,
                matchCase: matchCase,
                dotMatchesNewline: dotMatchesNewline
            )
            matches = result.matches
            truncated = result.truncated
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func runReplace() {
        do {
            let result = try TesseraCoreBridge.regexReplaceAll(
                text: text,
                pattern: pattern,
                replacement: replacement,
                matchCase: matchCase,
                dotMatchesNewline: dotMatchesNewline
            )
            text = result.text
            errorMessage = nil
            if result.truncated {
                onComplete("Replaced \(result.count) match(es); stopped at 10,000 limit.")
            } else {
                onComplete("Replaced \(result.count) match(es).")
            }
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}

private struct FormatSheet: View {
    @Binding var encoding: String
    @Binding var eol: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("Character Encoding") {
                    Picker("Encoding", selection: $encoding) {
                        ForEach(TesseraCoreBridge.supportedEncodings, id: \.self) { option in
                            Text(option).tag(option)
                        }
                    }
                    .pickerStyle(.inline)
                }

                Section("Line Ending") {
                    Picker("Line Ending", selection: $eol) {
                        ForEach(TesseraCoreBridge.supportedEols, id: \.self) { option in
                            Text(option).tag(option)
                        }
                    }
                    .pickerStyle(.segmented)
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
