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

private struct TactilePress: ViewModifier {
    let pressed: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var enabled

    func body(content: Content) -> some View {
        content
            .scaleEffect(pressed && enabled && !reduceMotion ? 0.97 : 1)
            .opacity(enabled ? (pressed ? 0.68 : 1) : 0.4)
            .animation(reduceMotion ? nil : .easeOut(duration: pressed ? 0.08 : 0.14), value: pressed)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
    }
}

private struct DelayedProgress: ViewModifier {
    let running: Bool
    @State private var visible = false

    func body(content: Content) -> some View {
        content
            .opacity(running && visible ? 0 : 1)
            .overlay {
                if running && visible {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                }
            }
            .onChange(of: running) { _, active in
                if !active { visible = false }
            }
            .task(id: running) {
                guard running else { return }
                try? await Task.sleep(for: .milliseconds(180))
                guard !Task.isCancelled else { return }
                visible = true
            }
    }
}

extension View {
    func delayedProgress(_ running: Bool) -> some View {
        modifier(DelayedProgress(running: running))
    }
}

/// Compact rounded chip whose tappable area is at least 44 × 44 pt, matching the status bar chips.
struct TesseraChipButtonStyle: ButtonStyle {
    enum Emphasis {
        case standard
        case selected
        case prominent
    }

    var emphasis: Emphasis = .standard

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return configuration.label
            .lineLimit(1)
            .padding(.horizontal, 10)
            .frame(minWidth: 30, minHeight: 30)
            .foregroundStyle(emphasis == .prominent ? TesseraTheme.elevated : Color.primary)
            .background(background, in: shape)
            .overlay {
                switch emphasis {
                case .standard: shape.strokeBorder(TesseraTheme.hairline, lineWidth: 1)
                case .selected: shape.strokeBorder(TesseraTheme.accent, lineWidth: 1.5)
                case .prominent: EmptyView()
                }
            }
            .modifier(TactilePress(pressed: configuration.isPressed))
    }

    private var background: Color {
        switch emphasis {
        case .standard: TesseraTheme.gutter
        case .selected: TesseraTheme.accent.opacity(0.16)
        case .prominent: TesseraTheme.accent
        }
    }
}

/// Borderless icon button with a 44 × 44 pt tappable area.
struct TesseraIconButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .labelStyle(.iconOnly)
            .modifier(TactilePress(pressed: configuration.isPressed))
    }
}

/// List row button that dims while pressed; `.plain` shows no press state once a label sets its own colors.
struct TesseraRowButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.5 : 1)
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
