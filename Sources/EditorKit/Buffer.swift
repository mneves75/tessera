import AppKit
import Foundation
import NppCore

/// A buffer's own failures, distinct from engine and file-system ones.
public enum BufferError: Error, Equatable, LocalizedError {
	case engineUnavailable
	case untitledHasNoFile
	case readOnly
	case unsupportedCodePage(Int)

	public var errorDescription: String? {
		switch self {
		case .engineUnavailable: "The editing engine could not be created."
		case .untitledHasNoFile: "This document has no file yet; use Save As."
		case .readOnly: "The document is read-only."
		case let .unsupportedCodePage(codePage):
			"Code page \(codePage) is not available in this build."
		}
	}
}

/// The interactive answers a buffer needs. The decision logic stays in `Buffer`; the app supplies
/// the sheets, and tests supply fixed answers, so no rule depends on the UI.
@MainActor
public struct BufferPrompts {
	/// *Save Current Modification*: true means "yes, save first".
	public var saveCurrentModification: () async -> Bool
	/// *Lose Undo Ability Warning*: true means "continue anyway".
	public var loseUndoAbility: () async -> Bool
	/// Reload from Disk on a dirty buffer: true means "discard the changes and reload".
	public var reloadLosingChanges: () async -> Bool
	/// Performs the save the first prompt agreed to (Save As for an untitled buffer), reporting
	/// false when it was cancelled or failed.
	public var save: () async throws -> Bool

	public init(
		saveCurrentModification: @escaping () async -> Bool,
		loseUndoAbility: @escaping () async -> Bool,
		reloadLosingChanges: @escaping () async -> Bool,
		save: @escaping () async throws -> Bool
	) {
		self.saveCurrentModification = saveCurrentModification
		self.loseUndoAbility = loseUndoAbility
		self.reloadLosingChanges = reloadLosingChanges
		self.save = save
	}

	/// Every prompt answered "no": used where no decision is expected.
	public static var declining: BufferPrompts {
		BufferPrompts(
			saveCurrentModification: { false }, loseUndoAbility: { false },
			reloadLosingChanges: { false }, save: { false })
	}
}

/// One editable document and everything Notepad++ remembers about it (ADR 0004): where it lives,
/// its UniMode and code page, its EOL type, whether it is read-only, and whether it is unsaved.
///
/// The text stays in Scintilla. This type holds metadata only and relays every byte through
/// `Editor` and `DocumentIO`, so SwiftUI state can never diverge from the document. Every Scintilla
/// document is UTF-8 (ADR 0006), so the document's code page is set once, at creation.
@MainActor
public final class Buffer {
	/// The engine document. M1 owns one editor per buffer; M2's BufferStore will attach the same
	/// Scintilla document to several views instead.
	public let editor: Editor

	/// "new 1" for an untitled buffer (Buffer.h:72), the file name once it has one.
	public private(set) var name: String
	public private(set) var fileURL: URL?
	public private(set) var encoding: EncodingState
	/// The buffer's EOL type: what the file had, or the new-document default when it had none. It is
	/// also Scintilla's EOL mode, so Enter inserts this break (ENC-EOL-1).
	public private(set) var eol: EOLType
	public private(set) var isReadOnly: Bool
	public private(set) var isLargeFile: Bool
	/// True while the buffer differs from disk.
	public private(set) var isDirty = false
	/// `setSavePointDirty` (Buffer.cpp:329): after a conversion the undo history is gone, so the
	/// save point cannot be the only source of "dirty". Cleared by load and save only.
	public private(set) var isSavePointDirty = false

	/// Notepad++'s new-document default (Parameters.h:499-500). ADR 0006 turns an ANSI default into
	/// UTF-8, which is what a new document is here.
	public static let newDocumentUniMode = UniMode.utf8NoBOM
	public static let newDocumentEOL = EOLType.windows

	/// Called after any change a view should redraw: dirty state, metadata, title.
	public var onChange: (() -> Void)?
	/// Called for every engine notification, after the buffer's own bookkeeping.
	public var onNotification: ((EditorNotification) -> Void)?

	public var isUntitled: Bool { fileURL == nil }

	/// Open puts a file in a new window, except when the front window holds an untitled, unmodified,
	/// empty document, which it replaces (Notepad++ behavior, VIEW-OPEN-1 step 3).
	public var canBeReplacedByOpen: Bool { isUntitled && !isDirty && text.isEmpty }

	/// Window title: "*name - Tessera" while dirty (the asterisk is Notepad++'s marker).
	public var windowTitle: String {
		"\(isDirty ? "*" : "")\(name) - Tessera"
	}

	public var text: Data { editor.text }

	/// `SCI_CANUNDO`, which the encoding prompts ask about (NppCommands.cpp:3055).
	public var canUndo: Bool { editor.send(Sci.SCI_CANUNDO) != 0 }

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
		// One document, one code page: UTF-8 for its whole life (ADR 0006).
		editor.send(Sci.SCI_SETCODEPAGE, wParam: Sci.SC_CP_UTF8)
		editor.send(Sci.SCI_SETEOLMODE, wParam: eol.scintillaEOLMode)
		editor.onNotification = { [weak self] notification in
			self?.handle(notification)
		}
	}

	// MARK: - Creation and loading

	/// A new empty document, numbered the way Notepad++ numbers untitled buffers.
	public static func untitled(number: Int) throws -> Buffer {
		guard let editor = Editor() else { throw BufferError.engineUnavailable }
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

	/// Open fills an untitled buffer instead of opening a second window: the same buffer — and so the
	/// same window and editor — takes on the file (VIEW-OPEN-1 step 3).
	public func adoptFile(at url: URL, options: NPCLoadOptions) throws {
		try load(contentsOf: url, options: options)
	}

	/// File > Reload from Disk (ENC-RELOAD-1). A dirty buffer asks first; the reload then starts from
	/// the buffer's own code page (Buffer.cpp:1095), so a chosen code page survives.
	public func reloadFromDisk(options: NPCLoadOptions, prompts: BufferPrompts) async throws {
		guard fileURL != nil else { throw BufferError.untitledHasNoFile }
		if isDirty, await !prompts.reloadLosingChanges() {
			return
		}
		try reload(options: options, forcedCodePage: encoding.codePage, autodetect: encoding.codePage == -1)
	}

	/// Re-reads the file from disk, starting from `forcedCodePage` and, when `autodetect` is false,
	/// without uchardet (MainFileManager.disableAutoDetectEncoding4Loading).
	public func reload(options: NPCLoadOptions, forcedCodePage: Int, autodetect: Bool) throws {
		guard let url = fileURL else { throw BufferError.untitledHasNoFile }
		let reloadOptions = NPCLoadOptions()
		reloadOptions.defaultCodePage = options.defaultCodePage
		reloadOptions.detectsEncoding = autodetect
		reloadOptions.forcedCodePage = forcedCodePage
		try load(contentsOf: url, options: reloadOptions)
	}

	/// The shared body of reload and open-into-this-buffer.
	private func load(contentsOf url: URL, options: NPCLoadOptions) throws {
		let loaded = try DocumentIO.load(url: url, options: options)

		// A file that crossed the large-file threshold gets Scintilla's large-document mode before
		// its bytes arrive; a smaller file keeps the document it has.
		if loaded.isLargeFile && !isLargeFile {
			editor.useLargeDocument()
		}

		editor.isReadOnly = false
		editor.loadDocument(loaded.documentBytes)
		editor.isReadOnly = loaded.isReadOnly

		fileURL = url
		name = url.lastPathComponent
		isReadOnly = loaded.isReadOnly
		isLargeFile = loaded.isLargeFile
		encoding = EncodingState(
			uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM)
		setEOL(loaded.detectedEOL == .unknown ? Self.newDocumentEOL : loaded.detectedEOL)
		isDirty = false
		isSavePointDirty = false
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
		try save(to: url, replace: nil)
	}

	/// `replace` exists for the test that has to reach the replacement's failure path.
	func save(to url: URL, replace: DocumentIO.ReplaceOperation?) throws {
		// A failed save leaves the original untouched and the buffer dirty: the error is thrown
		// before any state changes.
		try DocumentIO.save(
			documentBytes: editor.text, uniMode: encoding.uniMode, codePage: encoding.codePage,
			to: url, replace: replace)

		fileURL = url
		name = url.lastPathComponent
		isReadOnly = false
		isDirty = false
		isSavePointDirty = false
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

	// MARK: - Encoding menu (ENC-MENU-1)

	/// Encoding > Encode in …: reinterpret the bytes as `mode` (NppCommands.cpp:2995-3101).
	public func encode(in mode: UniMode, options: NPCLoadOptions, prompts: BufferPrompts) async throws {
		if encoding.codePage != -1 {
			// A code page means the document was converted on load: the prompts come first, then the
			// code page is cleared, the mode set, and the file reloaded with uchardet off — the
			// reload's own detection decides the final mode and code page.
			guard try await confirmEncodingChange(prompts) else { return }
			applyEncoding(mode: mode, codePage: -1)
			guard fileURL != nil else { return }
			try reload(options: options, forcedCodePage: -1, autodetect: false)
			return
		}

		// No code page: only the mode changes. The original mode decides the dirty flag, and dirty
		// is never cleared here.
		let originalMode = encoding.uniMode
		guard originalMode != mode else { return }
		applyEncoding(mode: mode, codePage: -1)
		let shouldBeDirty = mode == .utf8NoBOM ? originalMode != .ansi : true
		if shouldBeDirty {
			setDirty(true)
		}
	}

	/// Encoding > Character sets (NppCommands.cpp:3103-3201): the same two prompts, then the code
	/// page and `uniUTF8_NoBOM`, then a reload with uchardet off. An untitled buffer keeps the code
	/// page without a reload; a buffer still dirty after the prompts is left unchanged.
	public func encode(inCodePage codePage: Int, options: NPCLoadOptions, prompts: BufferPrompts) async throws {
		guard NPCEncoding.isCodePageSupported(codePage) else {
			throw BufferError.unsupportedCodePage(codePage)
		}
		guard try await confirmEncodingChange(prompts) else { return }
		guard !isDirty else { return }

		applyEncoding(mode: .utf8NoBOM, codePage: codePage)
		guard fileURL != nil else { return }
		try reload(options: options, forcedCodePage: codePage, autodetect: false)
	}

	/// The two prompts of NppCommands.cpp:3036-3089 and 3140-3146, in Notepad++'s order.
	private func confirmEncodingChange(_ prompts: BufferPrompts) async throws -> Bool {
		if isDirty {
			guard await prompts.saveCurrentModification() else { return false }
			guard try await prompts.save() else { return false }
			editor.send(Sci.SCI_EMPTYUNDOBUFFER)
		}
		if canUndo {
			guard await prompts.loseUndoAbility() else { return false }
		}
		return true
	}

	/// Encoding > Convert to … (NppCommands.cpp:3203-3430): convert the text, then empty the undo
	/// history and mark the save point itself dirty, so typing and undoing back to the conversion
	/// still leaves the buffer dirty.
	public func convert(to mode: UniMode, ansiCodePage: Int) throws {
		guard !isReadOnly else { throw BufferError.readOnly }
		guard mode != .ansi else { return }  // Convert to ANSI is disabled (ENC-SYS-1)

		if encoding.codePage != -1 {
			// The document is already UTF-8; only the recorded mode changes.
			guard mode != encoding.uniMode else { return }
			applyEncoding(mode: mode, codePage: -1)
		} else {
			guard mode != encoding.uniMode else { return }

			let wasANSI = encoding.uniMode == .ansi || encoding.uniMode == .ascii7Bit
			if wasANSI && mode != .ansi {
				// The document holds ANSI bytes: decode them into UTF-8 text, which is what
				// Notepad++'s cut-and-paste through Scintilla's UTF-8 code page achieves.
				let utf8 = try DocumentIO.documentBytes(fromBytes: editor.text, codePage: ansiCodePage)
				editor.loadDocument(utf8)
			}

			applyEncoding(mode: mode, codePage: -1)
		}

		editor.send(Sci.SCI_EMPTYUNDOBUFFER)
		editor.send(Sci.SCI_SETSAVEPOINT)
		isSavePointDirty = true
		setDirty(true)
	}

	// MARK: - EOL

	/// Edit > EOL Conversion: rewrites every line break and marks the buffer dirty
	/// (NppCommands.cpp:2973-2992). A read-only buffer ignores it, as in Notepad++.
	public func convertEOL(to newEOL: EOLType) {
		guard !isReadOnly else { return }
		editor.send(Sci.SCI_CONVERTEOLS, wParam: newEOL.scintillaEOLMode)
		setEOL(newEOL)
		onChange?()
	}

	/// The buffer's EOL type is Scintilla's EOL mode, so Enter inserts this break (ENC-EOL-1).
	private func setEOL(_ newEOL: EOLType) {
		eol = newEOL
		editor.send(Sci.SCI_SETEOLMODE, wParam: newEOL.scintillaEOLMode)
	}

	// MARK: - Metadata

	/// Records an encoding change without touching the text. The document stays UTF-8 either way.
	private func applyEncoding(mode: UniMode, codePage: Int) {
		encoding = EncodingState(
			uniMode: mode, codePage: codePage, hasBOM: mode.writesBOM && codePage == -1)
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
			isDirty = true
			onChange?()
		case Sci.SCN_SAVEPOINTREACHED:
			// NppNotification.cpp:145-147: a conversion's save point stays dirty even at the
			// Scintilla save point, so undoing back to it cannot clean the buffer.
			isDirty = isSavePointDirty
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
