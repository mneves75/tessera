import SwiftUI

struct EditorTelemetryBar: View {
    let cursorLine: Int
    let cursorColumn: Int
    let stats: TextStats
    let encoding: String
    let eol: String
    let hasMixedEols: Bool
    @Binding var wrapLines: Bool
    @Binding var showLineNumbers: Bool
    let isClosing: Bool
    let onOpenInspector: () -> Void
    let onOpenGoToLine: () -> Void

    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    var body: some View {
        VStack(spacing: 0) {
            Rectangle()
                .fill(TesseraTheme.hairline)
                .frame(height: 1)

            ViewThatFits(in: .horizontal) {
                regularLayout
                compactLayout
                phoneLayout
                ScrollView(.horizontal, showsIndicators: false) {
                    phoneLayout
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(TesseraTheme.elevated)
        }
    }

    private var regularLayout: some View {
        HStack(spacing: 12) {
            cursorChip
            telemetryMetrics
            Spacer(minLength: 8)
            quickToggles
            formatChip
        }
    }

    private var compactLayout: some View {
        HStack(spacing: 8) {
            cursorChip
            reserved("000000L • 000.00 MB", displaying: "\(stats.lines)L • \(formattedBytes(stats.bytes))")
                .font(.caption.monospaced())
                .monospacedDigit()
                .foregroundStyle(.secondary)
            Spacer(minLength: 4)
            formatChip
        }
    }

    // iPhones have no room for the reserved counts beside both chips; the inspector shows them.
    private var phoneLayout: some View {
        HStack(spacing: 8) {
            cursorChip
            Spacer(minLength: 4)
            formatChip
        }
    }

    private var cursorChip: some View {
        Button(action: onOpenGoToLine) {
            reserved("Ln 000000, Col 000000", displaying: "Ln \(cursorLine), Col \(cursorColumn)")
                .accessibilityElement(children: .ignore)
                .font(.caption.monospaced().weight(.medium))
                .monospacedDigit()
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background(TesseraTheme.gutter, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .disabled(isClosing)
        .accessibilityLabel("Line \(cursorLine), Column \(cursorColumn)")
        .accessibilityHint("Double-tap to go to line")
        .hoverEffect(.highlight)
    }

    @ViewBuilder
    private var telemetryMetrics: some View {
        if !dynamicTypeSize.isAccessibilitySize {
            HStack(spacing: 10) {
                reserved("000000 Ln", displaying: "\(stats.lines) Ln")
                reserved("00000000 Wd", displaying: "\(stats.words) Wd")
                reserved("000.00 MB", displaying: formattedBytes(stats.bytes))
            }
            .font(.caption.monospaced())
            .monospacedDigit()
            .foregroundStyle(.secondary)
        }
    }

    // Reserve the largest count width before document statistics arrive or change.
    private func reserved(_ placeholder: String, displaying value: String) -> some View {
        Text(verbatim: placeholder)
            .hidden()
            .accessibilityHidden(true)
            .overlay(alignment: .leading) { Text(verbatim: value) }
            .fixedSize()
    }

    @ViewBuilder
    private var quickToggles: some View {
        if horizontalSizeClass == .regular {
            HStack(spacing: 4) {
                Button("Line Numbers", systemImage: "list.number") {
                    showLineNumbers.toggle()
                }
                .buttonStyle(TesseraIconButtonStyle())
                .foregroundStyle(showLineNumbers ? TesseraTheme.accent : .secondary)
                .frame(width: 44, height: 44)
                .hoverEffect(.highlight)

                Button("Word Wrap", systemImage: wrapLines ? "text.word.spacing" : "arrow.left.and.right.text.vertical") {
                    wrapLines.toggle()
                }
                .buttonStyle(TesseraIconButtonStyle())
                .foregroundStyle(wrapLines ? TesseraTheme.accent : .secondary)
                .frame(width: 44, height: 44)
                .hoverEffect(.highlight)
            }
        }
    }

    private var formatChip: some View {
        Button(action: onOpenInspector) {
            HStack(spacing: 6) {
                Text(encoding)
                    .font(.caption.monospaced().weight(.medium))
                Text("•")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                if hasMixedEols {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.caption2)
                        .foregroundStyle(TesseraTheme.amberWarning)
                    Text(differentiateWithoutColor ? "\(eol) MIXED" : "\(eol)*")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(TesseraTheme.amberWarning)
                } else {
                    Text(eol)
                        .font(.caption.monospaced().weight(.medium))
                }
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .background(TesseraTheme.gutter, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .strokeBorder(hasMixedEols ? TesseraTheme.amberWarning.opacity(0.6) : TesseraTheme.hairline, lineWidth: 1)
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .disabled(isClosing)
        .accessibilityLabel(hasMixedEols ? "Encoding \(encoding), mixed line endings defaulting to \(eol)" : "Encoding \(encoding), line ending \(eol)")
        .accessibilityHint("Opens encoding and line ending inspector")
        .hoverEffect(.highlight)
    }

    private func formattedBytes(_ count: Int) -> String {
        if count < 1024 {
            return "\(count) B"
        }
        let kb = Double(count) / 1024.0
        if kb < 1024 {
            return String(format: "%.1f KB", kb)
        }
        return String(format: "%.2f MB", kb / 1024.0)
    }
}
