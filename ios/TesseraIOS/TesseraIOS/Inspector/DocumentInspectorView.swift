import SwiftUI

struct DocumentInspectorView: View {
    @Binding var encoding: String
    @Binding var eol: String
    let stats: TextStats
    let text: String
    let exceptions: [EolException]
    let documentRevision: UInt64
    let hasMixedEols: Bool
    let isLossyLocked: Bool
    let isUnlockDisabled: Bool
    let isReadOnly: Bool
    let loadGeneration: UInt64
    let isBackgroundBusy: Bool
    let errorMessage: String?
    @Binding var wrapLines: Bool
    @Binding var showLineNumbers: Bool
    @Binding var fontScaleStep: Int
    let onNormalizeEols: () -> Bool
    let onSaveUtf8Copy: () -> Void
    let onConfirmLossyOverwrite: (UInt64) -> Bool
    let runTransform: @MainActor (String, String, String, String, [EolException]) async throws -> TransformResult?
    let onApplyTransform: (String, [EolException], UInt64) -> ReplaceApplyStatus
    let onComplete: (String) -> Void
    let onDismiss: () -> Void

    @State private var confirmOverwrite = false
    @State private var confirmOverwriteGeneration: UInt64?
    @State private var activeTask: Task<Void, Never>?
    @State private var activeTaskID = UUID()
    @State private var transformError: String?

    var showsByteProtectionSection: Bool {
        isLossyLocked
    }

    private var pickerEncodings: [String] {
        TesseraCoreBridge.formatPickerEncodings(including: encoding)
    }

    private var isRunning: Bool {
        activeTask != nil || isBackgroundBusy
    }

    var body: some View {
        NavigationStack {
            Form {
                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(TesseraTheme.crimsonDanger)
                            .font(.footnote)
                    }
                }

                if showsByteProtectionSection {
                    Section("Byte Protection") {
                        Text("This file was lossy-decoded. Save a UTF-8 copy to preserve the original file, or confirm unlocking it for in-place overwrite.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)

                        Button("Save UTF-8 Copy…", systemImage: "square.and.arrow.up.on.square") {
                            onSaveUtf8Copy()
                            onDismiss()
                        }

                        Button("Unlock & Allow Overwriting Original", systemImage: "lock.open", role: .destructive) {
                            confirmOverwriteGeneration = loadGeneration
                            confirmOverwrite = true
                        }
                        .disabled(isUnlockDisabled)
                    }
                }

                Section("Editor View") {
                    Toggle("Word Wrap", isOn: $wrapLines)
                    Toggle("Line Numbers", isOn: $showLineNumbers)
                    Stepper("Text Size: \(fontScaleLabel)", value: $fontScaleStep, in: -3...6)
                }

                Section("Statistics") {
                    LabeledContent("Lines", value: "\(stats.lines)")
                        .monospacedDigit()
                    LabeledContent("Words", value: "\(stats.words)")
                        .monospacedDigit()
                    LabeledContent("Characters", value: "\(stats.chars)")
                        .monospacedDigit()
                    LabeledContent("UTF-8 Bytes", value: "\(stats.bytes) B")
                        .monospacedDigit()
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
                        Button("Normalize All Line Breaks to \(eol)", systemImage: "arrow.triangle.2.circlepath") {
                            _ = onNormalizeEols()
                        }
                    }
                }

                Section {
                    Group {
                        Button("Sort Lines Ascending") { apply("sort_asc", label: "Sorted lines ascending.") }
                        Button("Sort Lines Descending") { apply("sort_desc", label: "Sorted lines descending.") }
                        Button("Sort Lines Case-Insensitive") { apply("sort_ci_asc", label: "Sorted lines (case-insensitive).") }
                        Button("Trim Trailing Whitespace") { apply("trim_trailing", label: "Trimmed trailing spaces and tabs.") }
                        Button("Remove Consecutive Duplicates") { apply("dedup_consecutive", label: "Removed consecutive duplicates.") }
                        Button("Remove Blank Lines") { apply("remove_empty", label: "Removed blank lines.") }
                    }
                    .disabled(isReadOnly || isRunning)
                } header: {
                    // The spinner keeps its place in the header, so the operations never shift
                    // under a finger when background work starts or ends.
                    HStack(spacing: 8) {
                        Text("Line Operations")
                        Color.clear
                            .frame(width: 20, height: 20)
                            .delayedProgress(isRunning)
                            .accessibilityElement()
                            .accessibilityLabel("Operation in progress")
                            .accessibilityHidden(!isRunning)
                    }
                } footer: {
                    if let transformError {
                        Text(transformError)
                            .foregroundStyle(TesseraTheme.crimsonDanger)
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
            }
            .navigationTitle("Document Inspector")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done", action: onDismiss)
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
                        onDismiss()
                    }
                }
                Button("Cancel", role: .cancel) {
                    confirmOverwriteGeneration = nil
                }
            } message: {
                Text("Undecodable bytes from the original file were replaced when loading.")
            }
            .onChange(of: transformError) { _, message in
                if let message { AccessibilityNotification.Announcement(message).post() }
            }
            .onDisappear {
                activeTask?.cancel()
                activeTask = nil
            }
        }
    }

    private var fontScaleLabel: String {
        if fontScaleStep == 0 { return "Default" }
        return fontScaleStep > 0 ? "+\(fontScaleStep)" : "\(fontScaleStep)"
    }

    private func apply(_ operation: String, label: String) {
        guard !isReadOnly, !isRunning else { return }
        let source = text
        let currentEncoding = encoding
        let currentEol = eol
        let currentExceptions = exceptions
        let targetRevision = documentRevision
        transformError = nil
        let taskID = UUID()
        activeTaskID = taskID
        activeTask = Task {
            defer {
                if activeTaskID == taskID {
                    activeTask = nil
                }
            }
            do {
                guard let result = try await runTransform(
                    source,
                    operation,
                    currentEncoding,
                    currentEol,
                    currentExceptions
                ) else {
                    transformError = "Previous document operation is still finishing."
                    return
                }
                guard !Task.isCancelled else { return }
                switch onApplyTransform(result.text, result.exceptions, targetRevision) {
                case .applied, .unchanged:
                    transformError = nil
                    onComplete(label)
                case .staleRevision:
                    transformError = "Document changed; transform cancelled."
                }
            } catch {
                guard !Task.isCancelled else { return }
                transformError = error.localizedDescription
            }
        }
    }
}
