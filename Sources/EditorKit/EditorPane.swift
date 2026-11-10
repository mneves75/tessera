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
		editor.documentOwner = next
		guard let next else {
			editor.attach(nil)
			return
		}
		// A document released under us (its buffer was closed while a question about it was open) is
		// refused by the bridge: show nothing instead of handing the engine a dangling pointer.
		guard editor.attach(next.document) else {
			buffer = nil
			editor.attach(nil)
			return
		}
		applyLanguage(of: next)
		editor.apply(store.viewState(for: next, in: view) ?? .initial)
	}

	/// Whether this view owns the keyboard. The pane of the active view is the one typing edits and
	/// the one the status bar and Save read (VIEW-TAB-1), so it claims the keyboard even when AppKit
	/// attaches its view later, which is what a revealed sub view does.
	public func setKeyboardFocusOwner(_ isOwner: Bool) {
		editor.wantsKeyboardFocus = isOwner
	}

	/// Drops this pane's reference without storing per-view state: the buffer is being closed.
	func detach() {
		buffer = nil
		editor.documentOwner = nil
		editor.attach(nil)
	}

	/// Stores this view's caret, scroll position and folds for `buffer` (`saveCurrentPos`).
	func savePosition(of buffer: Buffer) {
		guard self.buffer === buffer else { return }
		store.setViewState(editor.readViewState(), for: buffer, in: view)
	}

	/// The document's text was replaced under this view (a reload from disk): restyle it and put the
	/// stored position back, which is what `activateBuffer` does after `reloadBuffer`
	/// (NppIO.cpp:606-637).
	func contentWasReloaded(of buffer: Buffer) {
		guard self.buffer === buffer else { return }
		editor.colourise()
		buffer.markRestyled()
		editor.apply(store.viewState(for: buffer, in: view) ?? .initial)
	}

	/// `ScintillaEditView::activateBuffer`'s `defineDocType`/`setWordChars`/`setCRLF` steps: the
	/// lexer and word characters belong to the document, the EOL mode to the document too.
	///
	/// The document is styled only when its lexer changed or it has not been styled since its text
	/// last changed (`bufferUpdated`'s BufferChangeLexing step, ScintillaEditView.cpp:2462-2469), so
	/// switching back to a tab does not re-lex the whole document. What was configured is recorded on
	/// the buffer, because the lexer belongs to the Scintilla document, not to this view
	/// (`ScintillaBase::DocumentLexState()`, ScintillaBase.cxx:642-647).
	private func applyLanguage(of buffer: Buffer) {
		let lexerName = buffer.isLargeFile
			? "null"
			: (LanguageCatalog.lexerName(forLanguageName: buffer.languageName)
				?? LanguageCatalog.lexerName(forFileNamed: buffer.name) ?? "null")
		var lexerChanged = false
		if lexerName != buffer.appliedLexerName {
			do {
				try editor.setLexer(lexerName)
				if lexerName == "cpp" {
					editor.setKeywords(LanguageCatalog.cppKeywords, forList: 0)
				}
				// Fold levels come from the lexer's "fold" property, which Notepad++ sets per language in
				// langs.xml. It has to follow the lexer, because the property belongs to the lexer
				// instance (`LexState::PropSet`, ScintillaBase.cxx:706-713), and precedes the styling
				// that computes the levels.
				setLexerProperty("fold", "1")
				buffer.markLanguageApplied(lexerName)
				lexerChanged = true
			} catch {
				NSLog("Tessera: lexer unavailable: %@", String(describing: error))
			}
		}
		if lexerChanged || buffer.needsLexing {
			editor.colourise()
			buffer.markRestyled()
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
