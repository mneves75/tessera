import SwiftUI
import UIKit

enum TesseraTheme {
    static let canvas = Color("EditorCanvasBackground")
    static let gutter = Color("EditorGutterBackground")
    static let elevated = Color("EditorSurfaceElevated")
    static let hairline = Color("EditorHairline")
    static let matchHighlight = Color("EditorMatchHighlight")
    static let activeMatchHighlight = Color("EditorActiveMatchHighlight")
    static let accent = Color("AccentColor")

    static let amberWarning = Color(light: Color(red: 0.71, green: 0.38, blue: 0.0), dark: Color(red: 0.94, green: 0.64, blue: 0.23))
    static let crimsonDanger = Color(light: Color(red: 0.79, green: 0.16, blue: 0.22), dark: Color(red: 1.0, green: 0.42, blue: 0.42))
    static let emeraldSuccess = Color(light: Color(red: 0.07, green: 0.48, blue: 0.40), dark: Color(red: 0.20, green: 0.78, blue: 0.66))

    static func editorUIFont(scaleStep: Int) -> UIFont {
        let base = UIFont.preferredFont(forTextStyle: .body).pointSize
        let delta = CGFloat(max(-3, min(6, scaleStep))) * 1.5
        let targetSize = max(11, base + delta)
        return UIFont.monospacedSystemFont(ofSize: targetSize, weight: .regular)
    }

    static func gutterUIFont(scaleStep: Int) -> UIFont {
        let base = UIFont.preferredFont(forTextStyle: .caption1).pointSize
        let delta = CGFloat(max(-3, min(6, scaleStep))) * 1.0
        let targetSize = max(9, base + delta)
        return UIFont.monospacedDigitSystemFont(ofSize: targetSize, weight: .medium)
    }
}

private extension Color {
    init(light: Color, dark: Color) {
        self.init(uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(dark) : UIColor(light)
        })
    }
}

extension UIColor {
    static let tesseraCanvas = UIColor(named: "EditorCanvasBackground") ?? .systemBackground
    static let tesseraGutter = UIColor(named: "EditorGutterBackground") ?? .secondarySystemBackground
    static let tesseraHairline = UIColor(named: "EditorHairline") ?? .separator
    static let tesseraMatchHighlight = UIColor(named: "EditorMatchHighlight") ?? .systemYellow.withAlphaComponent(0.3)
    static let tesseraActiveMatchHighlight = UIColor(named: "EditorActiveMatchHighlight") ?? .systemOrange.withAlphaComponent(0.5)
    static let tesseraAccent = UIColor(named: "AccentColor") ?? .systemTeal
}
