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

	public var description: String {
		switch self {
		case let .lexerUnavailable(name, reason):
			"Lexer \"\(name)\" is unavailable: \(reason)"
		}
	}
}

/// A Boost.Regex search failure, carrying the message Boost produced.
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
	private let editorView: NPEEditorView

	/// Called for every notification the engine sends, on the main actor.
	public var onNotification: ((EditorNotification) -> Void)?

	public override init() {
		// Scintilla's Cocoa view asks AppKit for cursors while it initialises, and NSCursor returns nil
		// until an NSApplication exists — which a test process only has once something asks for one.
		_ = NSApplication.shared
		editorView = NPEEditorView(frame: NSRect(x: 0, y: 0, width: 800, height: 600))
		super.init()
		editorView.delegate = self
	}

	/// The view to host in SwiftUI or AppKit. The editor is its delegate and its owner.
	public var view: NSView { editorView }

	// MARK: - Document

	/// The whole document as its stored bytes; the engine always runs in UTF-8.
	public var text: Data {
		get { editorView.documentBytes }
		set { editorView.documentBytes = newValue }
	}

	public func setText(_ text: Data) {
		editorView.documentBytes = text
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

	/// Replaces the word list `list` (0-8) with `keywords`, the names Notepad++'s stylers provide.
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
	/// Returns `nil` when nothing matched and throws `BoostRegexError` when Boost rejected or
	/// failed the pattern.
	public func regexSearch(_ pattern: String, in range: Range<Int>? = nil) throws -> Range<Int>? {
		let length = send(Sci.SCI_GETLENGTH)
		let start = range?.lowerBound ?? 0
		let end = range?.upperBound ?? length
		guard start >= 0, end >= start, end <= length else {
			return nil
		}
		send(Sci.SCI_SETTARGETRANGE, wParam: start, lParam: end)
		send(Sci.SCI_SETSEARCHFLAGS, wParam: Sci.SCFIND_REGEXP)

		let found = pattern.withCString { pointer in
			send(
				Sci.SCI_SEARCHINTARGET, wParam: Int(strlen(pointer)),
				lParam: Int(bitPattern: pointer))
		}
		// Notepad++'s Boost search reports an invalid pattern as -2 and another failure as -3;
		// Scintilla's own convention reserves -1 for "not found".
		switch found {
		case Sci.INVALID_POSITION:
			return nil
		case ..<0:
			throw BoostRegexError(message: editorView.boostRegexErrorMessage)
		default:
			break
		}
		let matchEnd = send(Sci.SCI_GETTARGETEND)
		return found..<matchEnd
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

	/// Sets the caret colour from a 0xRRGGBB value.
	public func setCaretColour(_ rgb: Int) {
		send(Sci.SCI_SETCARETFORE, wParam: 0, lParam: Self.colorRef(rgb))
	}

	// MARK: - Raw access

	/// Sends a Scintilla message. Message numbers and parameters are the SCI_* values in `Sci`.
	@discardableResult
	public func send(_ message: Int, wParam: Int = 0, lParam: Int = 0) -> Int {
		editorView.message(UInt32(truncatingIfNeeded: message), wParam: UInt(bitPattern: wParam), lParam: lParam)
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
