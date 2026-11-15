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

	/// The language and appearance this view's styles were last set for. Colours belong to the view,
	/// so a clone shown in the other view needs its own setup (ScintillaEditView::defineDocType).
	private var appliedStyling: LanguageStyling?

	/// Called for every engine notification: the status bar and the tab titles follow it.
	public var onNotification: ((EditorNotification) -> Void)?

	/// Text starts this far from the margins. Notepad++'s default left padding is 0; this is a macOS
	/// adaptation (docs/spec/12-macos-integration.md, ui-chrome slice 2d).
	public static let textInset = 6

	init?(view: EditorViewID, store: BufferStore) {
		guard let editor = Editor() else { return nil }
		self.view = view
		self.editor = editor
		self.store = store
		editor.send(Sci.SCI_SETMARGINLEFT, lParam: Self.textInset)
		editor.onNotification = { [weak self] notification in
			// Every paint follows a scroll, a resize or an edit, any of which can change the last
			// visible line; Notepad++ re-sizes the margin there (NppNotification.cpp:566-589).
			if notification.code == Sci.SCN_PAINTED {
				self?.updateLineNumberWidth()
			}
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

	/// The shown buffer's language changed: set the view up for it now (`bufferUpdated`'s
	/// BufferChangeLanguage step, ScintillaEditView.cpp:2457-2461).
	func languageDidChange(of buffer: Buffer) {
		guard self.buffer === buffer else { return }
		applyLanguage(of: buffer)
	}

	/// The appearance changed: the shown buffer is set up again with the other styles file
	/// (STYLE-APPEAR-1).
	func appearanceDidChange() {
		guard let buffer else { return }
		applyLanguage(of: buffer)
	}

	/// `ScintillaEditView::activateBuffer`'s `defineDocType`/`setCRLF` steps.
	///
	/// Notepad++ runs `defineDocType` on every activation. Here the setup runs when this view's colours
	/// or the document's lexer are not already for the buffer's language in the current appearance;
	/// a fresh lexer takes new word lists and unstyles the whole document, so setting up a document
	/// that already had it would cost a full re-lex on every tab switch. After a setup, or when the
	/// text changed since the last styling, the document is styled again (`bufferUpdated`'s
	/// BufferChangeLexing step, ScintillaEditView.cpp:2463-2469).
	private func applyLanguage(of buffer: Buffer) {
		// A large file keeps the `null` lexer whatever language it is given (Buffer.cpp:350-354).
		let language = buffer.isLargeFile ? LanguageStyles.plainText : buffer.languageName
		let styling = LanguageStyling(language: language, appearance: store.appearance)
		var setUp = false
		if styling != appliedStyling || styling != buffer.appliedStyling {
			let styles = store.languageStyles.styles(for: styling.appearance)
			do {
				try styles.apply(language: styling.language, to: editor.engineView)
				try styles.applyGlobalStyles(to: editor.engineView)
			} catch {
				NSLog(
					"Tessera: the %@ language could not be set up: %@", styling.language,
					String(describing: error))
			}
			appliedStyling = styling
			buffer.markStyled(styling)
			setUp = true
		}
		if setUp || buffer.needsLexing {
			editor.colourise()
			buffer.markRestyled()
		}
		editor.send(Sci.SCI_SETEOLMODE, wParam: buffer.eol.scintillaEOLMode)
		// The line-number style's font may have changed with the setup.
		updateLineNumberWidth()
	}

	// MARK: - Line-number margin (ui-chrome slice 2d)

	/// Notepad++'s dynamic line-number width (ScintillaEditView::updateLineNumberWidth,
	/// ScintillaEditView.cpp:3581-3611), which follows the last visible line's digits. It does nothing
	/// while no line is on screen, so the paint that follows the first layout sizes it.
	func updateLineNumberWidth() {
		do {
			try store.languageStyles.styles(for: store.appearance).updateLineNumberWidth(of: editor.engineView)
		} catch {
			NSLog("Tessera: the line-number margin could not be sized: %@", String(describing: error))
		}
	}

	/// VIEW-EXT-1's *Update2End* values scroll to the end after a reload
	/// (`performPostReload`, Notepad_plus.cpp:6882-6890).
	public func scrollToEnd() {
		editor.send(Sci.SCI_DOCUMENTEND)
	}
}
