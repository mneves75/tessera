import AppKit
import EditorKit
import SwiftUI

/// Hosts one view's engine view. The document, its styling and its undo history live in Scintilla,
/// and its colours come from Notepad++'s styles files through EditorKit. The view is the pane's for
/// the app's whole life, so the engine never sees a view swap when tabs change.
struct EditorPaneView: NSViewRepresentable {
	let pane: EditorPane

	func makeNSView(context: Context) -> NSView {
		pane.editor.view
	}

	func updateNSView(_ nsView: NSView, context: Context) {}
}

extension Appearance {
	/// The styles file a SwiftUI colour scheme reads (STYLE-APPEAR-1).
	init(_ scheme: ColorScheme) {
		self = scheme == .dark ? .dark : .light
	}
}

extension Color {
	/// A 0xRRGGBB value from the styles files.
	init(rgb: Int) {
		self.init(
			.sRGB, red: Double((rgb >> 16) & 0xFF) / 255, green: Double((rgb >> 8) & 0xFF) / 255,
			blue: Double(rgb & 0xFF) / 255)
	}
}
