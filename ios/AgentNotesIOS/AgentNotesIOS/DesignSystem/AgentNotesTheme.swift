import SwiftUI
import UIKit

/// Warm archival-ink identity for Agents Notes: parchment surfaces, copper accent and
/// serif prose, deliberately distinct from Tessera's emerald editor chrome.
enum AgentNotesTheme {
    static let canvas = Color("NotesCanvas")
    static let surface = Color("NotesSurface")
    static let sidebar = Color("NotesSidebar")
    static let hairline = Color("NotesHairline")
    static let accent = Color("AccentColor")
    static let ochre = Color("NotesOchre")

    static let danger = Color(light: Color(red: 0.72, green: 0.16, blue: 0.16), dark: Color(red: 1.0, green: 0.45, blue: 0.40))
    static let success = Color(light: Color(red: 0.16, green: 0.44, blue: 0.30), dark: Color(red: 0.45, green: 0.82, blue: 0.62))

    static let titleFont = Font.system(.title3, design: .serif).weight(.semibold)
    static let proseFont = Font.system(.body, design: .serif)
    static let captionFont = Font.system(.caption, design: .default)

    static func editorFont(for dynamicTypeSize: DynamicTypeSize) -> UIFont {
        _ = dynamicTypeSize
        let base = UIFontDescriptor.preferredFontDescriptor(withTextStyle: .body)
        let serif = base.withDesign(.serif) ?? base
        let pointSize = min(serif.pointSize, 30)
        return UIFontMetrics(forTextStyle: .body)
            .scaledFont(for: UIFont(descriptor: serif, size: pointSize), maximumPointSize: 30)
    }

    static func monoFont(for dynamicTypeSize: DynamicTypeSize) -> UIFont {
        _ = dynamicTypeSize
        let base = UIFont.preferredFont(forTextStyle: .subheadline)
        return UIFontMetrics(forTextStyle: .subheadline)
            .scaledFont(
                for: UIFont.monospacedSystemFont(ofSize: base.pointSize, weight: .regular),
                maximumPointSize: 22
            )
    }
}

/// Compact rounded chip whose tappable area is at least 44 × 44 pt.
struct NotesChipButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return configuration.label
            .lineLimit(1)
            .padding(.horizontal, 10)
            .frame(minWidth: 30, minHeight: 30)
            .foregroundStyle(Color.primary)
            .background(AgentNotesTheme.surface, in: shape)
            .overlay { shape.strokeBorder(AgentNotesTheme.hairline, lineWidth: 1) }
            .opacity(isEnabled ? (configuration.isPressed ? 0.55 : 1) : 0.4)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
    }
}

/// List row button that dims while pressed; `.plain` shows no press state once a label sets its own colors.
struct NotesRowButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.5 : 1)
    }
}

extension Date {
    /// "há 2 horas", "ontem". A fixed label instead of a ticking counter, so anything under a
    /// minute reads "agora" and stays true until the view is next drawn.
    func notesRelativeLabel(now: Date = .now) -> String {
        guard now.timeIntervalSince(self) >= 60 else { return "agora" }
        return formatted(
            Date.RelativeFormatStyle(presentation: .named, unitsStyle: .wide, locale: Locale(identifier: "pt_BR"))
        )
    }
}

extension UIColor {
    static let notesCanvas = UIColor(named: "NotesCanvas") ?? .systemBackground
    static let notesSurface = UIColor(named: "NotesSurface") ?? .secondarySystemBackground
    static let notesSidebar = UIColor(named: "NotesSidebar") ?? .secondarySystemBackground
    static let notesHairline = UIColor(named: "NotesHairline") ?? .separator
    static let notesAccent = UIColor(named: "AccentColor") ?? .systemOrange
    static let notesOchre = UIColor(named: "NotesOchre") ?? .systemYellow
}

private extension Color {
    init(light: Color, dark: Color) {
        self.init(uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(dark) : UIColor(light)
        })
    }
}
