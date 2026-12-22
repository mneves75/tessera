import SwiftUI

struct FindMatchesSheet: View {
    static let rowLimit = 200

    let text: String
    let pattern: String
    let matches: [RegexMatch]
    let truncated: Bool
    let onSelectMatch: (RegexMatch, Int) -> Void

    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var matchCountLabel: String {
        "\(matches.count)\(truncated ? "+" : "")"
    }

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

                Section {
                    ForEach(Array(matches.prefix(Self.rowLimit).enumerated()), id: \.element.id) { index, match in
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

                                Text(MatchSnippet.make(in: text, utf16Start: match.utf16Start, utf16End: match.utf16End))
                                    .font(.callout.monospaced())
                                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 2)
                                    .foregroundStyle(.primary)

                                Spacer(minLength: 6)

                                Text("\(match.utf16Start)")
                                    .font(.caption2.monospaced())
                                    .monospacedDigit()
                                    .foregroundStyle(.tertiary)
                            }
                        }
                        .buttonStyle(TesseraRowButtonStyle())
                    }
                } header: {
                    // A regex is case-sensitive text; the default header style would uppercase it.
                    Text("Matches for /\(pattern)/ (\(matchCountLabel))")
                        .textCase(nil)
                } footer: {
                    if matches.count > Self.rowLimit {
                        Text("Showing first \(Self.rowLimit) of \(matchCountLabel)")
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
}

/// One-line preview of a match with a little surrounding text.
enum MatchSnippet {
    /// Returns the match with up to `context` UTF-16 units on each side, kept inside the match's
    /// own line. The cost depends on the window, not on the line: a minified file is one line of
    /// several megabytes. Neither edge splits a surrogate pair or a grapheme cluster.
    static func make(
        in text: String,
        utf16Start: Int,
        utf16End: Int,
        context: Int = 60,
        maxMatchLength: Int = 120
    ) -> String {
        let ns = text as NSString
        let length = ns.length
        guard utf16Start >= 0, utf16Start <= length else {
            return ""
        }
        let fullMatchEnd = min(max(utf16End, utf16Start), length)
        let matchEnd = min(fullMatchEnd, utf16Start + max(0, maxMatchLength))
        let matchWasCut = matchEnd < fullMatchEnd

        var lower = utf16Start
        let lowerLimit = max(0, utf16Start - max(0, context))
        while lower > lowerLimit, !isLineBreak(ns.character(at: lower - 1)) {
            lower -= 1
        }

        var upper = matchEnd
        let endsOnLineBreak = matchEnd > utf16Start && isLineBreak(ns.character(at: matchEnd - 1))
        if !matchWasCut, !endsOnLineBreak {
            let upperLimit = min(length, matchEnd + max(0, context))
            while upper < upperLimit, !isLineBreak(ns.character(at: upper)) {
                upper += 1
            }
        }

        // Move an edge that landed inside a cluster: away from the match when the whole cluster
        // is context, outward when the match itself starts or ends inside it.
        if lower > 0, lower < length {
            let cluster = ns.rangeOfComposedCharacterSequence(at: lower)
            if cluster.location < lower {
                lower = NSMaxRange(cluster) <= utf16Start ? NSMaxRange(cluster) : cluster.location
            }
        }
        if upper > lower, upper < length {
            let cluster = ns.rangeOfComposedCharacterSequence(at: upper)
            if cluster.location < upper {
                upper = cluster.location >= matchEnd ? cluster.location : NSMaxRange(cluster)
            }
        }

        let hasTextBefore = lower > 0 && !isLineBreak(ns.character(at: lower - 1))
        let hasTextAfter = upper < length && !isLineBreak(ns.character(at: upper))
        let body = ns.substring(with: NSRange(location: lower, length: upper - lower))
            .trimmingCharacters(in: .newlines)
        return (hasTextBefore ? "…" : "") + body + (hasTextAfter ? "…" : "")
    }

    private static func isLineBreak(_ unit: unichar) -> Bool {
        unit == 0x000A || unit == 0x000D || unit == 0x2028 || unit == 0x2029
    }
}
