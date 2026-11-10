import AppKit
import Foundation
import NppEngine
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

}

/// Where a buffer's file stands relative to the buffer (`Buffer::Status`, Buffer.h:104-110).
public enum BufferFileStatus: Sendable, Equatable {
	/// The file is there and its last-write time is the one the buffer recorded.
	case regular
	/// The file's last-write time differs from the buffer's, in either direction (Buffer.cpp:536-540).
	case modified
	/// The file is gone (Buffer.cpp:495-511).
	case deleted
}

/// What the file system says about one path, as `Buffer::checkFileState` needs it: whether the file
/// is there, its last-write time in full precision, and its read-only attribute.
///
/// A value, so a test can say "the file is now newer" without touching a real file's clock.
public struct FileIdentity: Equatable, Sendable {
	public var exists: Bool
	public var modificationDate: Date?
	public var isReadOnly: Bool

	public init(exists: Bool, modificationDate: Date?, isReadOnly: Bool) {
		self.exists = exists
		self.modificationDate = modificationDate
		self.isReadOnly = isReadOnly
	}

	/// The real file system. Notepad++ reads the same two things (`WIN32_FILE_ATTRIBUTE_DATA`).
	public static func system(of url: URL) -> FileIdentity {
		let attributes = try? url.resourceValues(forKeys: [
			.isRegularFileKey, .contentModificationDateKey,
		])
		guard FileManager.default.fileExists(atPath: url.path) else {
			return FileIdentity(exists: false, modificationDate: nil, isReadOnly: false)
		}
		return FileIdentity(
			exists: true,
			modificationDate: attributes?.contentModificationDate,
			isReadOnly: !FileManager.default.isWritableFile(
				atPath: url.resolvingSymlinksInPath().path))
	}
}

/// The file-system questions the buffer store and the external-change check ask. The default is the
/// real file system; tests replace either answer. Main-actor only, like every engine and file call.
@MainActor
public struct FileProbe {
	public var identity: (URL) -> FileIdentity
	public var isDirectory: (URL) -> Bool

	public init(identity: @escaping (URL) -> FileIdentity, isDirectory: @escaping (URL) -> Bool) {
		self.identity = identity
		self.isDirectory = isDirectory
	}

	public static let system = FileProbe(
		identity: { FileIdentity.system(of: $0) },
		isDirectory: { url in
			var isDirectory: ObjCBool = false
			return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory)
				&& isDirectory.boolValue
		})
}

/// One buffer and everything Notepad++ remembers about it (ADR 0004): where it lives, its UniMode
/// and code page, its EOL type, whether it is read-only, and whether it is unsaved.
///
/// The text, the undo history, the save point and the read-only flag stay in the buffer's one
/// Scintilla document, which the store owns and views share; this type holds metadata and relays
/// every byte through `DocumentIO`, so SwiftUI state can never diverge from the document. Every
/// document is UTF-8 (ADR 0006), so its code page is set once, at creation.
@MainActor
public final class Buffer: Identifiable {
	public typealias ID = Int

	/// The identity the tab lists hold, assigned by the store (Notepad++'s BufferID).
	public let id: Int
	/// The buffer's one Scintilla document, held by the store. Opaque on purpose: only the store
	/// attaches it to views.
	let document: NPEDocument
	/// The store that created this buffer; buffers never outlive it.
	unowned let store: BufferStore

	/// "new 1" for an untitled buffer (Buffer.h:72), the file name once it has one.
	public private(set) var name: String
	public private(set) var fileURL: URL?
	public private(set) var encoding: EncodingState
	/// The buffer's EOL type: what the file had, or the new-document default when it had none. It is
	/// also the document's EOL mode, so Enter inserts this break (ENC-EOL-1).
	public private(set) var eol: EOLType
	/// True while the document is opened in Scintilla's large-file mode, which is fixed at creation.
	public private(set) var isLargeFile: Bool

	/// `Buffer::_isFileReadOnly`: the file's own attribute, from the last load or check.
	public private(set) var isFileReadOnly = false
	/// `Buffer::_currentStatus`: regular, modified by another program, or deleted (VIEW-EXT-1).
	public private(set) var fileStatus: BufferFileStatus = .regular
	/// `Buffer::_timeStamp`: the file's last-write time this buffer is in sync with, in full
	/// precision — Notepad++ compares nothing else (Buffer.cpp:521-541).
	public private(set) var diskModificationDate: Date?

	/// Dirty state that does not come from the document: the buffer was marked dirty by an encoding
	/// change, by a deleted file, or by refusing an external reload (Buffer.cpp:868-870). Cleared by
	/// a load and by a save only.
	private var isMarkedDirty = false
	/// `setSavePointDirty` (Buffer.cpp:329): after a conversion the undo history is gone, so the
	/// save point cannot be the only source of "dirty".
	public private(set) var isSavePointDirty = false

	/// Notepad++'s new-document default (Parameters.h:499-500). ADR 0006 turns an ANSI default into
	/// UTF-8, which is what a new document is here.
	public static let newDocumentUniMode = UniMode.utf8NoBOM
	public static let newDocumentEOL = EOLType.windows

	public var isUntitled: Bool { fileURL == nil }

	/// The view that runs document commands for this buffer: the store's hidden scratch view,
	/// attached to the buffer while this is used (Notepad++'s `_pscratchTilla`, Buffer.cpp:841-847).
	public var editor: Editor { store.editor(for: self) }

	/// `SCI_GETREADONLY`, which belongs to the document: closing a clone never changes it.
	public var isReadOnly: Bool { editor.isReadOnly }

	/// True while the document differs from its save point, or while a change outside the document
	/// marked it unsaved. The tab title's asterisk and every close prompt read this.
	public var isDirty: Bool { isSavePointDirty || isMarkedDirty || editor.documentIsModified }

	/// Open replaces this buffer when it is the target view's only tab: untitled, unmodified, empty
	/// (VIEW-OPEN-1 step 3, Notepad_plus.cpp:4931-4952).
	public var canBeReplacedByOpen: Bool { isUntitled && !isDirty && text.isEmpty }

	/// Window title: "*name - Tessera" while dirty (the asterisk is Notepad++'s marker).
	public var windowTitle: String { "\(isDirty ? "*" : "")\(name) - Tessera" }

	public var text: Data { editor.text }

	/// `SCI_CANUNDO`, which the encoding prompts ask about (NppCommands.cpp:3055).
	public var canUndo: Bool { editor.send(Sci.SCI_CANUNDO) != 0 }

	init(
		id: Int, store: BufferStore, document: NPEDocument, name: String, fileURL: URL?,
		encoding: EncodingState, eol: EOLType, isLargeFile: Bool, isFileReadOnly: Bool = false,
		diskModificationDate: Date? = nil
	) {
		self.id = id
		self.store = store
		self.document = document
		self.name = name
		self.fileURL = fileURL
		self.encoding = encoding
		self.eol = eol
		self.isLargeFile = isLargeFile
		self.isFileReadOnly = isFileReadOnly
		self.diskModificationDate = diskModificationDate
	}

	// MARK: - Loading

	/// File > Reload from Disk (ENC-RELOAD-1). A dirty buffer asks first; the reload then starts from
	/// the buffer's own code page (Buffer.cpp:1095), so a chosen code page survives.
	public func reloadFromDisk(options: NPCLoadOptions, prompts: BufferPrompts) async throws {
		guard fileURL != nil else { throw BufferError.untitledHasNoFile }
		if isDirty, await !prompts.reloadLosingChanges() {
			return
		}
		try reload(
			options: options, forcedCodePage: encoding.codePage,
			autodetect: encoding.codePage == -1)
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

	/// The shared body of every load: open, reload from disk and an external change.
	///
	/// A reload keeps this buffer's document: the content is replaced inside it, so every view that
	/// shows the buffer, the undo-less save point and the store's reference all stay valid. A file
	/// that grew past the large-file threshold keeps the document it was opened with, because
	/// Scintilla fixes that option when the document is created (Editor.cxx:8449-8455).
	private func load(contentsOf url: URL, options: NPCLoadOptions) throws {
		let loaded = try DocumentIO.load(url: url, options: options)
		let editor = self.editor

		editor.isReadOnly = false
		editor.loadDocument(loaded.documentBytes)
		editor.isReadOnly = loaded.isReadOnly

		fileURL = url
		name = url.lastPathComponent
		isFileReadOnly = loaded.isReadOnly
		fileStatus = .regular
		diskModificationDate = store.fileProbe.identity(url).modificationDate
		encoding = EncodingState(
			uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM)
		setEOL(loaded.detectedEOL == .unknown ? Self.newDocumentEOL : loaded.detectedEOL)
		isMarkedDirty = false
		isSavePointDirty = false
		store.notifyChange()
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
		isFileReadOnly = false
		fileStatus = .regular
		diskModificationDate = store.fileProbe.identity(url).modificationDate
		isMarkedDirty = false
		isSavePointDirty = false
		encoding.hasBOM = encoding.uniMode.writesBOM
		editor.send(Sci.SCI_SETSAVEPOINT)
		store.notifyChange()
	}

	/// Save a Copy As: writes the bytes without adopting the new file.
	public func writeCopy(to url: URL) throws {
		try DocumentIO.save(
			documentBytes: editor.text, uniMode: encoding.uniMode, codePage: encoding.codePage,
			to: url)
	}

	// MARK: - External change (VIEW-EXT-1)

	/// `Buffer::checkFileState` (Buffer.cpp:430-602), which compares the file's last-write time in
	/// either direction — an older timestamp counts too — plus its read-only attribute. Returns true
	/// when the status changed, so the caller reacts once per change.
	public func checkFileState() -> Bool {
		// 1. An unsaved document cannot change by environment.
		guard let url = fileURL else { return false }
		let identity = store.fileProbe.identity(url)

		if !identity.exists {
			guard fileStatus != .deleted else { return false }
			fileStatus = .deleted
			if isFileReadOnly {
				isFileReadOnly = false
			}
			// "dirty since no match with filesystem" (Buffer.cpp:503).
			isMarkedDirty = true
			diskModificationDate = nil
			store.notifyChange()
			return true
		}

		if fileStatus == .deleted {
			// The document has returned from its grave (Buffer.cpp:512-527).
			isFileReadOnly = identity.isReadOnly
			editor.isReadOnly = identity.isReadOnly
			fileStatus = .modified
			diskModificationDate = identity.modificationDate
			store.notifyChange()
			return true
		}

		var changed = false
		if identity.isReadOnly != isFileReadOnly {
			isFileReadOnly = identity.isReadOnly
			editor.isReadOnly = identity.isReadOnly
			changed = true
		}
		if identity.modificationDate != diskModificationDate {
			diskModificationDate = identity.modificationDate
			fileStatus = .modified
			changed = true
		}
		if changed {
			store.notifyChange()
		}
		return changed
	}

	/// `notifyBufferChanged`'s *No* on a modified file: the text stays as it is, but the buffer no
	/// longer matches the disk, so it is dirty (Notepad_plus.cpp:6856-6865).
	public func markOutOfSyncWithDisk() {
		isMarkedDirty = true
		store.notifyChange()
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
			markDirty()
		}
	}

	/// Encoding > Character sets (NppCommands.cpp:3103-3201): the same two prompts, then the code
	/// page and `uniUTF8_NoBOM`, then a reload with uchardet off. An untitled buffer keeps the code
	/// page without a reload; a buffer still dirty after the prompts is left unchanged.
	public func encode(
		inCodePage codePage: Int, options: NPCLoadOptions, prompts: BufferPrompts
	) async throws {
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
		let editor = self.editor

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
		markDirty()
	}

	// MARK: - EOL

	/// Edit > EOL Conversion: rewrites every line break and marks the buffer dirty
	/// (NppCommands.cpp:2973-2992). A read-only buffer ignores it, as in Notepad++.
	public func convertEOL(to newEOL: EOLType) {
		guard !isReadOnly else { return }
		editor.send(Sci.SCI_CONVERTEOLS, wParam: newEOL.scintillaEOLMode)
		setEOL(newEOL)
		store.notifyChange()
	}

	/// The buffer's EOL type is the document's EOL mode, so Enter inserts this break (ENC-EOL-1).
	private func setEOL(_ newEOL: EOLType) {
		eol = newEOL
		editor.send(Sci.SCI_SETEOLMODE, wParam: newEOL.scintillaEOLMode)
	}

	// MARK: - Metadata

	/// Records an encoding change without touching the text. The document stays UTF-8 either way.
	private func applyEncoding(mode: UniMode, codePage: Int) {
		encoding = EncodingState(
			uniMode: mode, codePage: codePage, hasBOM: mode.writesBOM && codePage == -1)
		store.notifyChange()
	}

	private func markDirty() {
		isMarkedDirty = true
		store.notifyChange()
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
