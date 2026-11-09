import EditorKit
import SwiftUI

/// Readable colours for the token classes the cpp lexer produces, for one appearance.
struct Palette {
	let background: Int
	let text: Int
	let keyword: Int
	let comment: Int
	let string: Int
	let character: Int
	let number: Int
	let preprocessor: Int
	let oper: Int
	let lineNumber: Int
	let margin: Int
	let caret: Int

	init(_ scheme: ColorScheme) {
		switch scheme {
		case .dark:
			background = 0x1F1F24
			text = 0xDFDFE0
			keyword = 0xFC5FA3
			comment = 0x7F8C98
			string = 0xFC6A5D
			character = 0xFC6A5D
			number = 0xD0BF69
			preprocessor = 0xFD8F3F
			oper = 0xC9D1D9
			lineNumber = 0x7F8C98
			margin = 0x18181C
			caret = 0xDFDFE0
		default:
			background = 0xFFFFFF
			text = 0x1D1D1F
			keyword = 0xAD3DA4
			comment = 0x5D6C79
			string = 0xC41A16
			character = 0xC41A16
			number = 0x1C00CF
			preprocessor = 0x643820
			oper = 0x3E4B5B
			lineNumber = 0x8E8E93
			margin = 0xF4F4F6
			caret = 0x1D1D1F
		}
	}
}

/// Hosts the engine's view. The document, its styling and its undo history all live in Scintilla;
/// SwiftUI only supplies the appearance.
struct EditorScreen: View {
	@Environment(\.colorScheme) private var colorScheme

	var body: some View {
		EngineEditorView(colorScheme: colorScheme)
	}
}

private struct EngineEditorView: NSViewRepresentable {
	let colorScheme: ColorScheme

	@MainActor
	final class Coordinator {
		let editor: Editor?
		var appliedScheme: ColorScheme?

		init() {
			editor = Editor()
		}
	}

	func makeCoordinator() -> Coordinator {
		Coordinator()
	}

	func makeNSView(context: Context) -> NSView {
		guard let editor = context.coordinator.editor else {
			return Self.engineUnavailableView()
		}
		editor.loadDocument(SampleDocument.source)
		do {
			try editor.setLexer("cpp")
		} catch {
			NSLog("Tessera: %@", String(describing: error))
		}
		editor.setKeywords(SampleDocument.keywords, forList: 0)
		applyTheme(to: editor, scheme: colorScheme, coordinator: context.coordinator)
		return editor.view
	}

	func updateNSView(_ nsView: NSView, context: Context) {
		guard let editor = context.coordinator.editor,
			context.coordinator.appliedScheme != colorScheme
		else {
			return
		}
		applyTheme(to: editor, scheme: colorScheme, coordinator: context.coordinator)
	}

	private func applyTheme(to editor: Editor, scheme: ColorScheme, coordinator: Coordinator) {
		coordinator.appliedScheme = scheme
		let palette = Palette(scheme)

		editor.setDefaultFont(name: Editor.defaultFontName, size: Editor.defaultFontSize)
		editor.setStyle(Sci.STYLE_DEFAULT, foreground: palette.text, background: palette.background)
		// Copies the default style onto every style number, so per-style colours follow.
		editor.send(Sci.SCI_STYLECLEARALL)

		editor.setStyle(Sci.SCE_C_DEFAULT, foreground: palette.text, background: palette.background)
		editor.setStyle(Sci.SCE_C_COMMENT, foreground: palette.comment)
		editor.setStyle(Sci.SCE_C_COMMENTLINE, foreground: palette.comment)
		editor.setStyle(Sci.SCE_C_COMMENTDOC, foreground: palette.comment)
		editor.setStyle(Sci.SCE_C_NUMBER, foreground: palette.number)
		editor.setStyle(Sci.SCE_C_WORD, foreground: palette.keyword, bold: true)
		editor.setStyle(Sci.SCE_C_WORD2, foreground: palette.keyword)
		editor.setStyle(Sci.SCE_C_STRING, foreground: palette.string)
		editor.setStyle(Sci.SCE_C_CHARACTER, foreground: palette.character)
		editor.setStyle(Sci.SCE_C_STRINGEOL, foreground: palette.string)
		editor.setStyle(Sci.SCE_C_PREPROCESSOR, foreground: palette.preprocessor)
		editor.setStyle(Sci.SCE_C_OPERATOR, foreground: palette.oper)
		editor.setStyle(Sci.SCE_C_IDENTIFIER, foreground: palette.text)

		editor.setStyle(
			Sci.STYLE_LINENUMBER, foreground: palette.lineNumber, background: palette.margin)
		editor.setLineNumberMargin(width: 48)
		editor.setCaretColour(palette.caret)

		editor.colourise()
	}

	/// Shown only if the engine cannot be created at all (Scintilla initialisation failure).
	private static func engineUnavailableView() -> NSView {
		let label = NSTextField(labelWithString: "The editing engine could not be created.")
		label.translatesAutoresizingMaskIntoConstraints = false
		let container = NSView()
		container.addSubview(label)
		NSLayoutConstraint.activate([
			label.centerXAnchor.constraint(equalTo: container.centerXAnchor),
			label.centerYAnchor.constraint(equalTo: container.centerYAnchor),
		])
		return container
	}
}
