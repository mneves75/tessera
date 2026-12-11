import SwiftUI

struct FindMatchesSheet: View {
    let text: String
    let pattern: String
    let matches: [RegexMatch]
    let truncated: Bool
    let onSelectMatch: (RegexMatch, Int) -> Void

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if truncated {
                    Section {
                        Label("Stopped at 10,000 matches limit.", systemImage: "exclamationmark.triangle.fill")
                            .font(.footnote)
                            .foregroundStyle(TesseraTheme.amberWarning)
                    }
                }

                Section("Matches for /\(pattern)/ (\(matches.count)\(truncated ? "+" : ""))") {
                    ForEach(Array(matches.prefix(200).enumerated()), id: \.element.id) { index, match in
                        Button {
                            onSelectMatch(match, index)
                            dismiss()
                        } label: {
                            HStack(alignment: .firstTextBaseline, spacing: 10) {
                                Text("#\(index + 1)")
                                    .font(.caption.monospaced())
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                                    .frame(minWidth: 34, alignment: .leading)

                                Text(previewSnippet(for: match))
                                    .font(.callout.monospaced())
                                    .lineLimit(2)
                                    .foregroundStyle(.primary)

                                Spacer(minLength: 6)

                                Text("\(match.utf16Start)")
                                    .font(.caption2.monospaced())
                                    .monospacedDigit()
                                    .foregroundStyle(.tertiary)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .navigationTitle("Boost Regex Matches")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }

    private func previewSnippet(for match: RegexMatch) -> String {
        let ns = text as NSString
        guard match.utf16Start >= 0,
              match.utf16Start <= ns.length else {
            return ""
        }
        let len = max(0, min(match.utf16End - match.utf16Start, ns.length - match.utf16Start))
        let lineRange = ns.lineRange(for: NSRange(location: match.utf16Start, length: len))
        return ns.substring(with: lineRange)
            .trimmingCharacters(in: .newlines)
    }
}
