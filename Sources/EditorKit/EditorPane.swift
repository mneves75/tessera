import AppKit
import Foundation

/// One of the workspace's two editor views: a Scintilla view plus the buffer it currently shows.
///
/// A pane is one `ScintillaView` for its whole life; activating a buffer saves the outgoing buffer's
/// caret, scroll and fold state for this view, swaps the document (`SCI_SETDOCPOINTER`), applies the
/// buffer's language and restores the incoming buffer's state for this view
/// (`ScintillaEditView::activateBuffer`, ScintillaEditView.cpp:2342-2408).
///
/// Rejected: one Scintilla view per tab — simpler state, but hundreds of views for a large session
/// and a different reference-counting model from Notepad++'s (docs/spec/03-editing.md).
@MainActor
public final class EditorPane {
	public let view: EditorViewID
	public let editor: Editor
	/// The buffer this pane shows; nil only while the pane is detached.
	public private(set) var buffer: Buffer?

	private unowned let store: BufferStore

	/// Called for every engine notification: the status bar and the tab titles follow it.
	public var onNotification: ((EditorNotification) -> Void)?

	init?(view: EditorViewID, store: BufferStore) {
		guard let editor = Editor() else { return nil }
		self.view = view
		self.editor = editor
		self.store = store
		editor.onNotification = { [weak self] notification in
			self?.onNotification?(notification)
		}
		store.register(self)
	}

	/// Shows `next`, or detaches the view when it is nil.
	public func show(_ next: Buffer?) {
		guard next !== buffer else { return }
		if let current = buffer {
			store.setViewState(editor.readViewState(), for: current, in: view)
		}
		buffer = next
		guard let next else {
			editor.attach(nil)
			return
		}
		editor.attach(next.document)
		applyLanguage(of: next)
		editor.apply(store.viewState(for: next, in: view) ?? .initial)
	}

	/// Drops this pane's reference without storing per-view state: the buffer is being closed.
	func detach() {
		buffer = nil
		editor.attach(nil)
	}

	/// `ScintillaEditView::activateBuffer`'s `defineDocType`/`setWordChars`/`setCRLF` steps: the
	/// lexer and word characters belong to the view, the EOL mode to the document.
	private func applyLanguage(of buffer: Buffer) {
		let name = buffer.isLargeFile ? nil : LanguageCatalog.lexerName(forFileNamed: buffer.name)
		do {
			if let name {
				try editor.setLexer(name)
				if name == "cpp" {
					editor.setKeywords(LanguageCatalog.cppKeywords, forList: 0)
				}
			} else {
				try editor.setLexer("null")
			}
			// Fold levels come from the lexer's "fold" property, which Notepad++ sets per language in
			// langs.xml. It has to follow the lexer, because the property belongs to the lexer
			// instance (`LexState::PropSet`, ScintillaBase.cxx:706-713), and precedes the styling
			// that computes the levels.
			setLexerProperty("fold", "1")
			editor.colourise()
		} catch {
			NSLog("Tessera: lexer unavailable: %@", String(describing: error))
		}
		editor.send(Sci.SCI_SETEOLMODE, wParam: buffer.eol.scintillaEOLMode)
	}

	/// Sets a lexer property on the document (`SCI_SETPROPERTY`, which lexers read as `GetProperty`),
	/// the way Notepad++ applies langs.xml's lexer settings.
	private func setLexerProperty(_ name: String, _ value: String) {
		_ = name.withCString { key in
			value.withCString { text in
				editor.send(
					Sci.SCI_SETPROPERTY, wParam: Int(bitPattern: key),
					lParam: Int(bitPattern: text))
			}
		}
	}

	/// VIEW-EXT-1's *Update2End* values scroll to the end after a reload
	/// (`performPostReload`, Notepad_plus.cpp:6882-6890).
	public func scrollToEnd() {
		editor.send(Sci.SCI_DOCUMENTEND)
	}
}
