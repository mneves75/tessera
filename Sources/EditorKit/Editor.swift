import AppKit
import Foundation
import NppEngine

/// A notification from Notepad++'s engine, flattened to plain values.
public struct EditorNotification: Equatable, Sendable {
	/// SCN_* notification code (see `Sci.SCN_*`).
	public let code: Int
	public let position: Int
	public let modificationType: Int
	public let length: Int
	public let linesAdded: Int
	public let line: Int
	public let ch: Int
	public let modifiers: Int
	public let updated: Int
}

/// Failures raised by the engine façade.
public enum EditorError: Error, Equatable, Sendable, CustomStringConvertible {
	case lexerUnavailable(name: String, reason: String)
	case documentIsReadOnly
	case emptyPattern
	case invalidRange(start: Int, end: Int, length: Int)
	/// Scintilla reported a status other than SC_STATUS_OK, which means the message failed rather
	/// than returning a result (exceptions are caught by the engine and reported this way).
	case engineFailure(status: Int)

	public var description: String {
		switch self {
		case let .lexerUnavailable(name, reason):
			"Lexer \"\(name)\" is unavailable: \(reason)"
		case .documentIsReadOnly:
			"The document is read-only."
		case .emptyPattern:
			"The search pattern is empty."
		case let .invalidRange(start, end, length):
			"The range \(start)..<\(end) is outside the document (length \(length))."
		case let .engineFailure(status):
			switch status {
			case Sci.SC_STATUS_FAILURE:
				"The engine failed to complete the operation (status \(status))."
			case Sci.SC_STATUS_BADALLOC:
				"The engine ran out of memory (status \(status))."
			case Sci.SC_STATUS_OUTSIDE_DOCUMENT:
				"The operation addressed a position outside the document (status \(status))."
			default:
				"The engine reported status \(status)."
			}
		}
	}
}

/// A Boost.Regex search failure, carrying the message Boost produced. Distinct from
/// `EditorError.engineFailure` (the engine could not run the search at all) and from "no match".
public struct BoostRegexError: Error, Equatable, Sendable, CustomStringConvertible {
	public let message: String

	public var description: String { message }
}

/// A Notepad++-compatible editor document.
///
/// The text, the styling and the undo history belong to Scintilla. This type only relays commands
/// and never keeps a copy of the document.
@MainActor
public final class Editor: NSObject {
	/// Menlo, because it is an installed family with a real face for every weight. "SF Mono" is not:
	/// CoreText silently substitutes a proportional face for it, which also breaks bold text
	/// (scintilla/cocoa/QuartzTextStyleAttribute.h resolves the family).
	public static let defaultFontName = "Menlo"
	public static let defaultFontSize = 13

	private let editorView: NPEEditorView

	/// Called for every notification the engine sends, on the main actor.
	public var onNotification: ((EditorNotification) -> Void)?

	/// Fails when Scintilla's Cocoa view cannot be created; `NPEEditorView` logs the reason.
	/// The frame is only a starting size: the hosting view decides the final one.
	public init?(frame: NSRect = NSRect(x: 0, y: 0, width: 800, height: 600)) {
		guard let view = NPEEditorView(frame: frame) else {
			return nil
		}
		editorView = view
		super.init()
		editorView.delegate = self
	}

	/// The view to host in SwiftUI or AppKit. The editor is its delegate and its owner.
	public var view: NSView { editorView }

	// MARK: - Document

	/// The whole document as its stored bytes; the engine always runs in UTF-8.
	public var text: Data { editorView.documentBytes }

	/// Notepad++'s read-only mode: user edits and `setText` are refused.
	public var isReadOnly: Bool {
		get { send(Sci.SCI_GETREADONLY) != 0 }
		set { send(Sci.SCI_SETREADONLY, wParam: newValue ? 1 : 0) }
	}

	/// Replaces the document as an undoable edit. A read-only document refuses it, as Notepad++ does.
	public func setText(_ text: Data) throws {
		guard !isReadOnly else {
			throw EditorError.documentIsReadOnly
		}
		editorView.documentBytes = text
	}

	/// Loads a whole document the way Notepad++ does when opening a file: the content is replaced,
	/// the undo history is discarded and the save point moves onto the loaded text. A read-only
	/// document is loaded too — the flag is lifted for the load and restored afterwards.
	public func loadDocument(_ bytes: Data) {
		let wasReadOnly = isReadOnly
		if wasReadOnly {
			send(Sci.SCI_SETREADONLY, wParam: 0)
		}
		editorView.documentBytes = bytes
		send(Sci.SCI_EMPTYUNDOBUFFER)
		send(Sci.SCI_SETSAVEPOINT)
		if wasReadOnly {
			send(Sci.SCI_SETREADONLY, wParam: 1)
		}
	}

	/// Replaces this view's document with a large-document one, for files at or above 200 MB:
	/// Notepad++ creates the document with SC_DOCUMENTOPTION_STYLES_NONE |
	/// SC_DOCUMENTOPTION_TEXT_LARGE (Buffer.cpp:1002-1008) so styling costs no memory and positions
	/// are 64-bit, and it turns word wrap off for it (Buffer.cpp:983-991).
	/// `SCI_CREATEDOCUMENT` returns a document the caller owns; `SCI_SETDOCPOINTER` takes its own
	/// reference, so the creation reference is released immediately (Editor.cxx:8449-8463, 5556).
	public func useLargeDocument() {
		let document = send(
			Sci.SCI_CREATEDOCUMENT, wParam: 0,
			lParam: Sci.SC_DOCUMENTOPTION_STYLES_NONE | Sci.SC_DOCUMENTOPTION_TEXT_LARGE)
		guard document != 0 else {
			NSLog("Tessera: the engine could not create a large document")
			return
		}
		send(Sci.SCI_SETDOCPOINTER, wParam: 0, lParam: document)
		send(Sci.SCI_RELEASEDOCUMENT, wParam: 0, lParam: document)
		send(Sci.SCI_SETWRAPMODE, wParam: Sci.SC_WRAP_NONE)
	}

	// MARK: - Lexing

	/// Every lexer this build of Lexilla provides, including Notepad++'s user-defined-language lexer.
	public static var lexerNames: [String] { NPEEditorView.lexerNames }

	public func setLexer(_ name: String) throws {
		do {
			_ = try editorView.setLexerNamed(name)
		} catch {
			throw EditorError.lexerUnavailable(
				name: name, reason: (error as NSError).localizedDescription)
		}
	}

	/// Replaces one of the lexer's word lists. Notepad++ raises Scintilla's KEYWORDSET_MAX from 8 to
	/// 30, so `list` ranges over 0...`Sci.KEYWORDSET_MAX` (the cpp lexer's primary words are list 0,
	/// its secondary words list 1); a list outside that range is stored by the engine but never read.
	public func setKeywords(_ keywords: [String], forList list: Int) {
		let joined = keywords.joined(separator: " ")
		joined.withCString { pointer in
			_ = send(
				Sci.SCI_SETKEYWORDS, wParam: list, lParam: Int(bitPattern: pointer))
		}
	}

	/// Re-runs the lexer over `range` (the whole document by default).
	public func colourise(_ range: Range<Int>? = nil) {
		send(
			Sci.SCI_COLOURISE,
			wParam: range?.lowerBound ?? 0,
			lParam: range?.upperBound ?? -1)
	}

	/// The style number the lexer assigned at `position`.
	public func style(at position: Int) -> Int {
		send(Sci.SCI_GETSTYLEAT, wParam: position)
	}

	// MARK: - Search

	/// Runs Notepad++'s Boost.Regex search over `range` (the whole document by default).
	///
	/// Returns the match range, or `nil` when the pattern simply did not match. Throws
	/// `BoostRegexError` when Boost rejected the pattern and `EditorError` for a bad request or an
	/// engine failure. `matchCase` is explicit: Notepad++'s default is a case-insensitive search.
	public func regexSearch(_ pattern: String, matchCase: Bool, in range: Range<Int>? = nil) throws
		-> Range<Int>?
	{
		guard !pattern.isEmpty else {
			throw EditorError.emptyPattern
		}
		let length = send(Sci.SCI_GETLENGTH)
		let start = range?.lowerBound ?? 0
		let end = range?.upperBound ?? length
		guard start >= 0, end >= start, end <= length else {
			throw EditorError.invalidRange(start: start, end: end, length: length)
		}

		// Notepad++'s Boost search reports an invalid pattern as -2 and another failure as -3, and
		// Scintilla leaves the target on those positions (Editor.cxx:4430 only updates it when the
		// result is not -1), so keep the caller's target to put back on failure.
		let previousStart = send(Sci.SCI_GETTARGETSTART)
		let previousEnd = send(Sci.SCI_GETTARGETEND)
		send(Sci.SCI_SETTARGETRANGE, wParam: start, lParam: end)
		var flags = Sci.SCFIND_REGEXP
		if matchCase {
			flags |= Sci.SCFIND_MATCHCASE
		}
		send(Sci.SCI_SETSEARCHFLAGS, wParam: flags)

		// A zero can be a failure: ScintillaCocoa::WndProc turns an exception into a status and
		// returns 0 (ScintillaCocoa.mm:968-975), so the status must be read, not just the position.
		send(Sci.SCI_SETSTATUS, wParam: Sci.SC_STATUS_OK)
		let found = pattern.withCString { pointer in
			send(
				Sci.SCI_SEARCHINTARGET, wParam: Int(strlen(pointer)),
				lParam: Int(bitPattern: pointer))
		}
		let status = send(Sci.SCI_GETSTATUS)
		if let failure = Self.engineFailure(forStatus: status) {
			send(Sci.SCI_SETTARGETRANGE, wParam: previousStart, lParam: previousEnd)
			throw failure
		}
		switch found {
		case Sci.INVALID_POSITION:
			return nil
		case ..<0:
			send(Sci.SCI_SETTARGETRANGE, wParam: previousStart, lParam: previousEnd)
			throw BoostRegexError(message: editorView.boostRegexErrorMessage)
		default:
			return found..<send(Sci.SCI_GETTARGETEND)
		}
	}

	/// The typed failure a Scintilla status means, or nil when the message succeeded.
	/// Internal so the mapping is testable without provoking an engine exception.
	static func engineFailure(forStatus status: Int) -> EditorError? {
		status == Sci.SC_STATUS_OK ? nil : .engineFailure(status: status)
	}

	// MARK: - Presentation

	/// Sets the base font. Call `setStyle`/`colourise` afterwards.
	public func setDefaultFont(name: String, size: Int) {
		name.withCString { pointer in
			_ = send(
				Sci.SCI_STYLESETFONT, wParam: Sci.STYLE_DEFAULT, lParam: Int(bitPattern: pointer))
		}
		send(Sci.SCI_STYLESETSIZE, wParam: Sci.STYLE_DEFAULT, lParam: size)
	}

	/// Sets a style's colours from 0xRRGGBB values. `bold` is always applied.
	public func setStyle(
		_ style: Int, foreground: Int? = nil, background: Int? = nil, bold: Bool = false
	) {
		if let foreground {
			send(Sci.SCI_STYLESETFORE, wParam: style, lParam: Self.colorRef(foreground))
		}
		if let background {
			send(Sci.SCI_STYLESETBACK, wParam: style, lParam: Self.colorRef(background))
		}
		send(Sci.SCI_STYLESETBOLD, wParam: style, lParam: bold ? 1 : 0)
	}

	/// Shows the line-number margin at this width.
	public func setLineNumberMargin(width: Int) {
		send(Sci.SCI_SETMARGINTYPEN, wParam: 0, lParam: Sci.SC_MARGIN_NUMBER)
		send(Sci.SCI_SETMARGINWIDTHN, wParam: 0, lParam: width)
	}

	/// Sets the caret colour from a 0xRRGGBB value. SCI_SETCARETFORE takes the colour in wParam
	/// (Scintilla.iface SetCaretFore, Editor.cxx:8083).
	public func setCaretColour(_ rgb: Int) {
		send(Sci.SCI_SETCARETFORE, wParam: Self.colorRef(rgb))
	}

	// MARK: - Raw access

	/// Sends a Scintilla message. Message numbers and parameters are the SCI_* values in `Sci`.
	@discardableResult
	public func send(_ message: Int, wParam: Int = 0, lParam: Int = 0) -> Int {
		editorView.message(
			UInt32(truncatingIfNeeded: message), wParam: UInt(bitPattern: wParam), lParam: lParam)
	}

	// MARK: - Helpers

	/// Scintilla colours are COLORREF: 0x00BBGGRR.
	private static func colorRef(_ rgb: Int) -> Int {
		let red = (rgb >> 16) & 0xFF
		let green = (rgb >> 8) & 0xFF
		let blue = rgb & 0xFF
		return red | (green << 8) | (blue << 16)
	}
}

extension Editor: NPEEditorViewDelegate {
	public func editorView(
		_ editorView: NPEEditorView, didReceive notification: NPENotification
	) {
		onNotification?(
			EditorNotification(
				code: notification.code,
				position: notification.position,
				modificationType: notification.modificationType,
				length: notification.length,
				linesAdded: notification.linesAdded,
				line: notification.line,
				ch: notification.ch,
				modifiers: notification.modifiers,
				updated: notification.updated))
	}
}
