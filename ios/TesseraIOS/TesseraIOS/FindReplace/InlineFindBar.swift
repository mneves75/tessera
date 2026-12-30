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
    let isReplacing: Bool
    let isReadOnly: Bool

    let onFindMatches: () -> Void
    let onPreviousMatch: () -> Void
    let onNextMatch: () -> Void
    let onReplaceAll: () -> Void
    let onOpenAllMatches: () -> Void
    let onClose: () -> Void

    @FocusState private var patternFocused: Bool
    // Narrowest pattern field worth keeping beside the match controls; wider text sizes wrap instead.
    @ScaledMetric(relativeTo: .callout) private var patternFieldIdealWidth: CGFloat = 140

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    patternField
                    matchCounter
                    matchNavigation
                }
                VStack(alignment: .leading, spacing: 0) {
                    patternField
                    HStack(spacing: 8) {
                        matchCounter
                        Spacer(minLength: 0)
                        matchNavigation
                    }
                }
                VStack(alignment: .leading, spacing: 0) {
                    patternField
                    matchCounter
                        .frame(minHeight: 44)
                    matchNavigation
                }
            }

            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    optionToggles
                    Spacer(minLength: 4)
                    searchActions
                }
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 8) { optionToggles }
                    HStack(spacing: 8) { searchActions }
                }
            }

            if showReplaceRow {
                HStack(spacing: 8) {
                    TextField("Replace with ($1, \\1)", text: $replacement)
                        .font(.system(.callout, design: .monospaced))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .disabled(isReadOnly || isRunning)
                        .padding(.horizontal, 10)
                        .frame(minHeight: 44)
                        .background { fieldChrome }

                    Button(action: onReplaceAll) {
                        Text("Replace All")
                            .font(.caption.weight(.semibold))
                            .delayedProgress(isReplacing)
                            .tint(TesseraTheme.elevated)
                    }
                    .accessibilityLabel(isReplacing ? "Replacing matches" : "Replace All")
                    .buttonStyle(TesseraChipButtonStyle(emphasis: .prominent))
                    .disabled(pattern.isEmpty || isReadOnly || isRunning)
                }
            }
        }
        .toggleStyle(FindOptionToggleStyle())
        .padding(.horizontal, 14)
        .padding(.vertical, 4)
        .background(TesseraTheme.elevated)
        .overlay(alignment: .bottom) {
            Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
        }
        .onAppear {
            patternFocused = true
        }
    }

    private var patternField: some View {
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
                .buttonStyle(TesseraIconButtonStyle())
                .foregroundStyle(.secondary)
            }
        }
        .padding(.leading, 10)
        .padding(.trailing, pattern.isEmpty ? 10 : 0)
        .frame(minWidth: 0, idealWidth: patternFieldIdealWidth, maxWidth: .infinity, minHeight: 44)
        .background { fieldChrome }
    }

    // The fields keep their 36 pt look inside a 44 pt row.
    private var fieldChrome: some View {
        let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
        return shape
            .fill(TesseraTheme.canvas)
            .overlay { shape.strokeBorder(TesseraTheme.hairline, lineWidth: 1) }
            .padding(.vertical, 4)
    }

    private var matchCounter: some View {
        reserved(
            "00000/00000+",
            displaying: matches.isEmpty ? "" : "\(currentMatchIndex + 1)/\(matches.count)\(truncated ? "+" : "")",
            alignment: .trailing
        )
        .font(.caption.monospaced())
        .monospacedDigit()
        .foregroundStyle(.secondary)
        .accessibilityLabel(matches.isEmpty ? "" : "Match \(currentMatchIndex + 1) of \(matches.count)\(truncated ? " or more" : "")")
        .accessibilityHidden(matches.isEmpty)
    }

    private var matchNavigation: some View {
        HStack(spacing: 0) {
            Button("Previous Match", systemImage: "chevron.up", action: onPreviousMatch)
                .buttonStyle(TesseraIconButtonStyle())
                .disabled(matches.isEmpty)

            Button("Next Match", systemImage: "chevron.down", action: onNextMatch)
                .buttonStyle(TesseraIconButtonStyle())
                .disabled(matches.isEmpty)

            Button("Close Find", systemImage: "xmark", action: onClose)
                .buttonStyle(TesseraIconButtonStyle())
        }
    }

    @ViewBuilder
    private var optionToggles: some View {
        Toggle(isOn: $matchCase) {
            Text("Aa")
                .accessibilityLabel("Match case")
        }
        .font(.caption.monospaced().weight(.semibold))

        Toggle(isOn: $dotMatchesNewline) {
            Text(".*")
                .accessibilityLabel("Dot matches newline")
        }
        .font(.caption.monospaced().weight(.semibold))

        Toggle("Replace", isOn: $showReplaceRow)
            .font(.caption.weight(.medium))
    }

    @ViewBuilder
    private var searchActions: some View {
        // Always laid out, so the first results neither move Find nor re-wrap the row.
        Button(action: onOpenAllMatches) {
            reserved("List (00000+)", displaying: "List (\(matches.count)\(truncated ? "+" : ""))")
                .font(.caption.weight(.medium))
                .monospacedDigit()
        }
        .buttonStyle(TesseraChipButtonStyle())
        .disabled(matches.isEmpty)
        .opacity(matches.isEmpty ? 0 : 1)
        .accessibilityHidden(matches.isEmpty)

        Button(action: onFindMatches) {
            Text("Find")
                .font(.caption.weight(.semibold))
                .delayedProgress(isRunning && !isReplacing)
                .tint(TesseraTheme.elevated)
        }
        .buttonStyle(TesseraChipButtonStyle(emphasis: .prominent))
        .disabled(pattern.isEmpty || isRunning)
        .accessibilityLabel(isRunning && !isReplacing ? "Searching" : "Find")
    }

    // Reserve the widest expected value so results arriving or clearing never resize the bar.
    private func reserved(
        _ placeholder: String,
        displaying value: String,
        alignment: Alignment = .leading
    ) -> some View {
        Text(verbatim: placeholder)
            .lineLimit(1)
            .hidden()
            .accessibilityHidden(true)
            .overlay(alignment: alignment) {
                Text(verbatim: value)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
            }
            .fixedSize()
    }
}

private struct FindOptionToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label
        }
        .buttonStyle(TesseraChipButtonStyle(emphasis: configuration.isOn ? .selected : .standard))
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}
