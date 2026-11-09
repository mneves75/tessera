import AppKit
import Foundation
import NppCore

/// A buffer's own failures, distinct from engine and file-system ones.
public enum BufferError: Error, Equatable, LocalizedError {
	case engineUnavailable
	case untitledHasNoFile
	case readOnly

	public var errorDescription: String? {
		switch self {
		case .engineUnavailable: "The editing engine could not be created."
		case .untitledHasNoFile: "This document has no file yet; use Save As."
		case .readOnly: "The document is read-only."
		}
	}
}

/// One editable document and everything Notepad++ remembers about it (ADR 0004): where it lives,
/// its UniMode and code page, its EOL type, whether it is read-only, and whether it is unsaved.
///
/// The text stays in Scintilla. This type holds metadata only and relays every byte through
/// `Editor` and `DocumentIO`, so SwiftUI state can never diverge from the document.
@MainActor
public final class Buffer {
	/// The engine document. M1 owns one editor per buffer; M2's BufferStore will attach the same
	/// Scintilla document to several views instead.
	public let editor: Editor

	/// "new 1" for an untitled buffer (Buffer.h:72), the file name once it has one.
	public private(set) var name: String
	public private(set) var fileURL: URL?
	public private(set) var encoding: EncodingState
	/// The buffer's EOL type: what the file had, or the new-document default when it had none.
	public private(set) var eol: EOLType
	public private(set) var isReadOnly: Bool
	public private(set) var isLargeFile: Bool
	/// True while the buffer differs from disk, including metadata-only changes that will alter the
	/// saved bytes (an encoding or BOM change).
	public private(set) var isDirty = false

	/// Notepad++'s new-document default (Parameters.h:499-500, `NewDocDefaultSettings`).
	public static let newDocumentUniMode = UniMode.utf8NoBOM
	public static let newDocumentEOL = EOLType.windows

	/// Called after any change a view should redraw: dirty state, metadata, title.
	public var onChange: (() -> Void)?
	/// Called for every engine notification, after the buffer's own bookkeeping.
	public var onNotification: ((EditorNotification) -> Void)?

	public var isUntitled: Bool { fileURL == nil }

	/// Open puts a file in a new window, except when the front window holds an untitled, unmodified,
	/// empty document, which it replaces (Notepad++ behavior).
	public var canBeReplacedByOpen: Bool { isUntitled && !isDirty && text.isEmpty }

	/// Window title: "*name - Tessera" while dirty (the asterisk is Notepad++'s marker).
	public var windowTitle: String {
		"\(isDirty ? "*" : "")\(name) - Tessera"
	}

	public var text: Data { editor.text }

	private init(
		editor: Editor, name: String, fileURL: URL?, encoding: EncodingState, eol: EOLType,
		isReadOnly: Bool, isLargeFile: Bool
	) {
		self.editor = editor
		self.name = name
		self.fileURL = fileURL
		self.encoding = encoding
		self.eol = eol
		self.isReadOnly = isReadOnly
		self.isLargeFile = isLargeFile
		editor.onNotification = { [weak self] notification in
			self?.handle(notification)
		}
	}

	// MARK: - Creation and loading

	/// A new empty document, numbered the way Notepad++ numbers untitled buffers.
	public static func untitled(number: Int) throws -> Buffer {
		guard let editor = Editor() else { throw BufferError.engineUnavailable }
		editor.send(Sci.SCI_SETCODEPAGE, wParam: Sci.SC_CP_UTF8)
		return Buffer(
			editor: editor,
			name: "new \(number)",
			fileURL: nil,
			encoding: EncodingState(uniMode: newDocumentUniMode, codePage: -1, hasBOM: false),
			eol: newDocumentEOL,
			isReadOnly: false,
			isLargeFile: false)
	}

	/// Opens a file the way Notepad++ does: encoding detection in NppCore, the document bytes in
	/// Scintilla, the buffer's metadata from the load result.
	public static func open(url: URL, options: NPCLoadOptions) throws -> Buffer {
		let loaded = try DocumentIO.load(url: url, options: options)
		guard let editor = Editor() else { throw BufferError.engineUnavailable }

		// A 200 MB file needs Scintilla's large-document mode before the bytes arrive
		// (Buffer.cpp:1002-1008); the lexer and word wrap stay off for it.
		if loaded.isLargeFile {
			editor.useLargeDocument()
		}
		editor.send(Sci.SCI_SETCODEPAGE, wParam: loaded.scintillaCodePage)
		editor.isReadOnly = loaded.isReadOnly
		editor.loadDocument(loaded.documentBytes)

		return Buffer(
			editor: editor,
			name: loaded.url.lastPathComponent,
			fileURL: loaded.url,
			encoding: EncodingState(
				uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM),
			// loadFileData fills a missing line break with the new-document default (Buffer.cpp:246).
			eol: loaded.detectedEOL == .unknown ? Self.newDocumentEOL : loaded.detectedEOL,
			isReadOnly: loaded.isReadOnly,
			isLargeFile: loaded.isLargeFile)
	}

	/// Re-reads the file from disk into this buffer, keeping its identity. Used by Reload from Disk
	/// and by the Encoding menu's reinterpretation, which Notepad++ performs by reloading with
	/// auto-detection disabled (NppCommands.cpp:3095-3103).
	public func reload(options: NPCLoadOptions) throws {
		guard let url = fileURL else { throw BufferError.untitledHasNoFile }
		try load(contentsOf: url, options: options)
	}

	/// Open fills an untitled buffer instead of opening a second window: the same buffer — and so the
	/// same window and editor — takes on the file (Notepad++ behavior). The untitled number is freed
	/// because the buffer stops being untitled.
	public func adoptFile(at url: URL, options: NPCLoadOptions) throws {
		try load(contentsOf: url, options: options)
	}

	/// The shared body of reload and open-into-this-buffer.
	private func load(contentsOf url: URL, options: NPCLoadOptions) throws {
		let loaded = try DocumentIO.load(url: url, options: options)

		// A file that crossed the large-file threshold gets Scintilla's large-document mode before
		// its bytes arrive; a smaller file keeps the document it has.
		if loaded.isLargeFile && !isLargeFile {
			editor.useLargeDocument()
		}

		editor.send(Sci.SCI_SETCODEPAGE, wParam: loaded.scintillaCodePage)
		editor.isReadOnly = false
		editor.loadDocument(loaded.documentBytes)
		editor.isReadOnly = loaded.isReadOnly

		fileURL = url
		name = url.lastPathComponent
		isReadOnly = loaded.isReadOnly
		isLargeFile = loaded.isLargeFile
		encoding = EncodingState(
			uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM)
		eol = loaded.detectedEOL == .unknown ? Self.newDocumentEOL : loaded.detectedEOL
		isDirty = false
		editor.send(Sci.SCI_SETSAVEPOINT)
		onChange?()
	}

	// MARK: - Saving

	/// Writes to the buffer's file. A read-only file routes to Save As, as in Notepad++.
	public var needsSaveAs: Bool { fileURL == nil || isReadOnly }

	public func save() throws {
		guard let url = fileURL else { throw BufferError.untitledHasNoFile }
		guard !isReadOnly else { throw BufferError.readOnly }
		try save(to: url)
	}

	/// Writes the document to `url` and makes it the buffer's file.
	public func save(to url: URL) throws {
		// A failed save leaves the original untouched and the buffer dirty: the error is thrown
		// before any state changes.
		try DocumentIO.save(
			documentBytes: editor.text, uniMode: encoding.uniMode, codePage: encoding.codePage,
			to: url)

		fileURL = url
		name = url.lastPathComponent
		isReadOnly = false
		isDirty = false
		encoding.hasBOM = encoding.uniMode.writesBOM
		editor.send(Sci.SCI_SETSAVEPOINT)
		onChange?()
	}

	/// Save a Copy As: writes the bytes without adopting the new file.
	public func writeCopy(to url: URL) throws {
		try DocumentIO.save(
			documentBytes: editor.text, uniMode: encoding.uniMode, codePage: encoding.codePage,
			to: url)
	}

	// MARK: - Encoding menu

	/// Encoding > Encode in …: reinterpret the bytes. Notepad++ changes only the mode when no code
	/// page is set, and clears the code page and reloads from disk when one is
	/// (NppCommands.cpp:2994-3110).
	public func encode(in mode: UniMode, options: NPCLoadOptions) throws {
		if encoding.codePage != -1 {
			let forced = NPCLoadOptions()
			forced.detectsEncoding = false  // MainFileManager.disableAutoDetectEncoding4Loading()
			forced.ansiCodePage = options.ansiCodePage
			try reload(options: forced)
			applyEncoding(mode: mode, codePage: -1, ansiCodePage: options.ansiCodePage)
			setDirty(dirtyAfterReinterpretation(as: mode))
			return
		}

		guard encoding.uniMode != mode else { return }
		applyEncoding(mode: mode, codePage: -1, ansiCodePage: options.ansiCodePage)
		setDirty(dirtyAfterReinterpretation(as: mode))
	}

	/// `shouldBeDirty` in NppCommands.cpp:3010-3035: switching to ANSI only dirties a buffer that
	/// was UTF-8 without BOM; every other mode change dirties it.
	private func dirtyAfterReinterpretation(as mode: UniMode) -> Bool {
		mode == .ansi ? encoding.uniMode == .utf8NoBOM : true
	}

	/// Encoding > Character sets: reinterpret the file in that code page (NppCommands.cpp:3091-3155).
	public func encode(inCodePage codePage: Int, options: NPCLoadOptions) throws {
		let forced = NPCLoadOptions()
		forced.detectsEncoding = false
		forced.ansiCodePage = options.ansiCodePage
		forced.forcedCodePage = codePage

		if fileURL != nil {
			try reload(options: forced)
		} else {
			// An untitled buffer has no bytes on disk to reinterpret; keep its text and record the
			// code page, which is what Save will encode to.
			applyEncoding(mode: .utf8NoBOM, codePage: codePage, ansiCodePage: options.ansiCodePage)
			setDirty(true)
		}
	}

	/// Encoding > Convert to …: convert the text and mark the buffer dirty
	/// (NppCommands.cpp:3203-3430).
	public func convert(to mode: UniMode, ansiCodePage: Int) throws {
		guard !isReadOnly else { throw BufferError.readOnly }

		if encoding.codePage != -1 {
			// The document is already UTF-8; "Convert to ANSI" is the one case Notepad++ refuses.
			guard mode != .ansi else { return }
			applyEncoding(mode: mode, codePage: -1, ansiCodePage: ansiCodePage)
			setDirty(true)
			return
		}

		guard encoding.uniMode != mode else { return }

		let wasANSI = encoding.uniMode == .ansi || encoding.uniMode == .ascii7Bit
		if wasANSI && mode != .ansi {
			// The document holds raw ANSI bytes: decode them into UTF-8 text, which is what
			// Notepad++'s cut-and-paste through Scintilla's UTF-8 code page achieves.
			let utf8 = try DocumentIO.documentBytes(fromBytes: editor.text, codePage: ansiCodePage)
			editor.loadDocument(utf8)
		} else if !wasANSI && mode == .ansi {
			// The document holds UTF-8: encode it into the ANSI code page's bytes, the other
			// direction of the same cut-and-paste (unmappable characters become "?").
			let ansiBytes = try DocumentIO.bytes(fromDocumentBytes: editor.text, codePage: ansiCodePage)
			editor.loadDocument(ansiBytes)
		}

		applyEncoding(mode: mode, codePage: -1, ansiCodePage: ansiCodePage)
		setDirty(true)
	}

	// MARK: - EOL

	/// Edit > EOL Conversion: rewrites every line break and marks the buffer dirty
	/// (NppCommands.cpp:2973-2992). A read-only buffer ignores it, as in Notepad++.
	public func convertEOL(to newEOL: EOLType) {
		guard !isReadOnly else { return }
		editor.send(Sci.SCI_CONVERTEOLS, wParam: newEOL.scintillaEOLMode)
		eol = newEOL
		onChange?()
	}

	// MARK: - Metadata

	/// Records an encoding change without touching the text, and points Scintilla at the right code
	/// page: UTF-8 for every converted or Unicode buffer, the ANSI code page for raw bytes.
	private func applyEncoding(mode: UniMode, codePage: Int, ansiCodePage: Int) {
		encoding = EncodingState(
			uniMode: mode, codePage: codePage, hasBOM: mode.writesBOM && codePage == -1)
		let scintillaCodePage =
			(codePage != -1 || mode != .ansi && mode != .ascii7Bit)
			? Sci.SC_CP_UTF8 : ansiCodePage
		editor.send(Sci.SCI_SETCODEPAGE, wParam: scintillaCodePage)
		onChange?()
	}

	private func setDirty(_ dirty: Bool) {
		isDirty = dirty
		onChange?()
	}

	// MARK: - Notifications

	private func handle(_ notification: EditorNotification) {
		switch notification.code {
		case Sci.SCN_SAVEPOINTLEFT:
			// Scintilla reports the edit; Notepad++ then marks the tab dirty (Buffer.cpp:1002).
			isDirty = true
			onChange?()
		case Sci.SCN_SAVEPOINTREACHED:
			isDirty = false
			onChange?()
		default:
			break
		}
		onNotification?(notification)
	}
}

extension Buffer: Equatable {
	public nonisolated static func == (lhs: Buffer, rhs: Buffer) -> Bool {
		lhs === rhs
	}
}

extension Buffer: Hashable {
	public nonisolated func hash(into hasher: inout Hasher) {
		hasher.combine(ObjectIdentifier(self))
	}
}
