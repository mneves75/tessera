import SwiftUI

struct InlineFindBar: View {
    @Binding var pattern: String
    @Binding var replacement: String
    @Binding var matchCase: Bool
    @Binding var dotMatchesNewline: Bool
    @Binding var showReplaceRow: Bool

    let matches: [RegexMatch]
    let currentMatchIndex: Int
    let truncated: Bool
    let isRunning: Bool
    let isReadOnly: Bool
    let errorMessage: String?

    let onFindMatches: () -> Void
    let onPreviousMatch: () -> Void
    let onNextMatch: () -> Void
    let onReplaceAll: () -> Void
    let onOpenAllMatches: () -> Void
    let onClose: () -> Void

    @FocusState private var patternFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)

                    TextField("Regex pattern", text: $pattern)
                        .font(.system(.callout, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .submitLabel(.search)
                        .focused($patternFocused)
                        .onSubmit {
                            if matches.isEmpty {
                                onFindMatches()
                            } else {
                                onNextMatch()
                            }
                        }

                    if !pattern.isEmpty {
                        Button("Clear Search", systemImage: "xmark.circle.fill") {
                            pattern = ""
                        }
                        .labelStyle(.iconOnly)
                        .foregroundStyle(.secondary)
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(TesseraTheme.canvas, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .strokeBorder(TesseraTheme.hairline, lineWidth: 1)
                }

                matchCounterView

                Button("Previous Match", systemImage: "chevron.up", action: onPreviousMatch)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .frame(minWidth: 44, minHeight: 44)
                    .disabled(matches.isEmpty)

                Button("Next Match", systemImage: "chevron.down", action: onNextMatch)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .frame(minWidth: 44, minHeight: 44)
                    .disabled(matches.isEmpty)

                Button("Close Find", systemImage: "xmark", action: onClose)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .frame(minWidth: 44, minHeight: 44)
            }

            HStack(spacing: 8) {
                Toggle("Aa", isOn: $matchCase)
                    .toggleStyle(.button)
                    .controlSize(.small)
                    .font(.caption.monospaced().weight(.semibold))
                    .accessibilityLabel("Match case")

                Toggle(".*", isOn: $dotMatchesNewline)
                    .toggleStyle(.button)
                    .controlSize(.small)
                    .font(.caption.monospaced().weight(.semibold))
                    .accessibilityLabel("Dot matches newline")

                Toggle("Replace", isOn: $showReplaceRow)
                    .toggleStyle(.button)
                    .controlSize(.small)
                    .font(.caption.weight(.medium))

                Spacer(minLength: 4)

                if !matches.isEmpty {
                    Button("List (\(matches.count)\(truncated ? "+" : ""))", action: onOpenAllMatches)
                        .font(.caption.weight(.medium))
                        .monospacedDigit()
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                }

                Button(action: onFindMatches) {
                    if isRunning {
                        ProgressView()
                            .controlSize(.small)
                    } else {
                        Text("Find")
                            .font(.caption.weight(.semibold))
                    }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .disabled(pattern.isEmpty || isRunning)
            }

            if showReplaceRow {
                HStack(spacing: 8) {
                    TextField("Replace with ($1, \\1)", text: $replacement)
                        .font(.system(.callout, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .disabled(isReadOnly || isRunning)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 7)
                        .background(TesseraTheme.canvas, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .overlay {
                            RoundedRectangle(cornerRadius: 9, style: .continuous)
                                .strokeBorder(TesseraTheme.hairline, lineWidth: 1)
                        }

                    Button("Replace All", action: onReplaceAll)
                        .font(.caption.weight(.semibold))
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(pattern.isEmpty || isReadOnly || isRunning)
                }
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.caption)
                    .foregroundStyle(TesseraTheme.crimsonDanger)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(TesseraTheme.elevated)
        .overlay(alignment: .bottom) {
            Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
        }
        .onAppear {
            patternFocused = true
        }
    }

    @ViewBuilder
    private var matchCounterView: some View {
        if !matches.isEmpty {
            Text("\(currentMatchIndex + 1)/\(matches.count)\(truncated ? "+" : "")")
                .font(.caption.monospaced())
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .frame(minWidth: 42, alignment: .trailing)
        }
    }
}
