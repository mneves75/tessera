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
