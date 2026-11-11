import AppKit
import Foundation
import NppEngine
import NppCore

/// A buffer's own failures, distinct from engine and file-system ones.
public enum BufferError: Error, Equatable, LocalizedError {
	case engineUnavailable
	case untitledHasNoFile
	case readOnly
	/// Save found the path resolving to another file than the one the buffer was bound to, or to
	/// none (VIEW-EXT-1's safety addition): nothing was written.
	case fileChangedOnDisk(path: String)

	public var errorDescription: String? {
		switch self {
		case .engineUnavailable: "The editing engine could not be created."
		case .untitledHasNoFile: "This document has no file yet; use Save As."
		case .readOnly: "The document is read-only."
		case let .fileChangedOnDisk(path):
			"“\(path)” was replaced on disk after it was opened. It was not saved."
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
	/// false when it was cancelled or failed. The buffer is the one being re-encoded, which is not
	/// necessarily the active one.
	public var save: (Buffer) async throws -> Bool

	public init(
		saveCurrentModification: @escaping () async -> Bool,
		loseUndoAbility: @escaping () async -> Bool,
		reloadLosingChanges: @escaping () async -> Bool,
		save: @escaping (Buffer) async throws -> Bool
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
	/// The same last-write time as the FILETIME halves a session stores: 100 ns ticks since
	/// 1601-01-01 UTC, computed from `stat`'s seconds and nanoseconds with integer arithmetic only.
	/// Comparing ticks instead of dates is what keeps a 100 ns value from a session from looking
	/// different from the file it names.
	public var modificationTicks: UInt64?
	/// Which file the path resolves to: its device and inode after following symbolic links. Nil
	/// when the file is missing or the probe does not know (a test's value); Save compares it only
	/// when both sides have one (VIEW-EXT-1's safety addition).
	public var fileID: FileID?

	/// A file's device and inode, as `stat` reports them.
	public struct FileID: Equatable, Sendable {
		public var device: Int64
		public var inode: UInt64

		public init(device: Int64, inode: UInt64) {
			self.device = device
			self.inode = inode
		}
	}

	/// What Save is bound to (VIEW-EXT-1's safety addition): the file the path resolved to, no file
	/// at all (a deletion was found, or the path named nothing), or nothing known (a probe that
	/// reports no device and inode, such as a test's).
	public enum Binding: Equatable, Sendable {
		case unknown
		case absent
		case file(FileID)
	}

	/// The binding this identity describes.
	public var binding: Binding {
		guard exists else { return .absent }
		return fileID.map(Binding.file) ?? .unknown
	}

	public init(
		exists: Bool, modificationDate: Date?, isReadOnly: Bool, modificationTicks: UInt64? = nil,
		fileID: FileID? = nil
	) {
		self.exists = exists
		self.modificationDate = modificationDate
		self.isReadOnly = isReadOnly
		self.modificationTicks = modificationTicks
		self.fileID = fileID
	}

	/// The real file system. Notepad++ reads the same two things (`WIN32_FILE_ATTRIBUTE_DATA`).
	///
	/// `stat` and `access`, not `URL.resourceValues`: the URL resource cache answers with the values of
	/// an earlier run-loop pass, so a change made inside one pass would go unseen (Buffer.cpp:521-541
	/// reads the attributes fresh every time). `stat` follows a symbolic link, because the file the
	/// buffer reads and writes is the link's target: the link's own attributes never change when its
	/// target is edited or deleted, and saving through a link keeps the link (ENC-SAVE-1).
	public static func system(of url: URL) -> FileIdentity {
		var info = stat()
		guard stat(url.path, &info) == 0 else {
			return FileIdentity(exists: false, modificationDate: nil, isReadOnly: false)
		}
		// Full precision: APFS keeps nanoseconds, and a save followed by a check in the same second
		// must not look unchanged.
		let seconds =
			TimeInterval(info.st_mtimespec.tv_sec)
			+ TimeInterval(info.st_mtimespec.tv_nsec) / 1_000_000_000
		return FileIdentity(
			exists: true, modificationDate: Date(timeIntervalSince1970: seconds),
			isReadOnly: access(url.path, W_OK) != 0,
			modificationTicks: try? NPCSession.fileTime(
				unixSeconds: Int64(info.st_mtimespec.tv_sec),
				nanoseconds: Int64(info.st_mtimespec.tv_nsec)),
			fileID: FileID(device: Int64(info.st_dev), inode: UInt64(info.st_ino)))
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
	/// `Buffer::_isUserReadOnly`: the user's read-only toggle, kept apart from the file's attribute
	/// (Buffer.h). Only a session sets it until the read-only command arrives (M5). The document is
	/// read-only while either flag is set (`Buffer::isReadOnly`).
	public private(set) var isUserReadOnly = false
	/// `Buffer::_currentStatus`: regular, modified by another program, or deleted (VIEW-EXT-1).
	public private(set) var fileStatus: BufferFileStatus = .regular
	/// `Buffer::_timeStamp`: the file's last-write time this buffer is in sync with, in full
	/// precision — Notepad++ compares nothing else (Buffer.cpp:521-541).
	public private(set) var diskModificationDate: Date?
	/// The file Save is bound to: what the path resolved to at load, reload or the last save, and
	/// `absent` once the file is found deleted (VIEW-EXT-1's safety addition).
	public private(set) var fileBinding: FileIdentity.Binding

	/// `Buffer::_backupFileName`: the snapshot payload this buffer's unsaved edits live in, or nil
	/// when it has none (VIEW-SNAP-1).
	public private(set) var backupFilePath: String?
	/// `Buffer::_isModified`: the text changed since the last snapshot was written
	/// (NppNotification.cpp:73, cleared at Buffer.cpp:1402). Not the save point's dirty flag.
	public private(set) var hasChangedSinceSnapshot = false
	/// The buffer's language by its `langs.xml` name ("cpp", "python", "normal"), which keys the
	/// styles object (02-formats/langs.md, "Names of a language").
	public private(set) var languageName: String
	/// The `lang` a session stored that does not read back as this buffer's language (a value no
	/// Language menu item has, or one from a user-defined language): it is written back unchanged
	/// until the buffer's language changes, so a round trip through Tessera does not lose it (M4a T3).
	public private(set) var unreadSessionLanguage: String?
	/// `_hasLangBeenSetFromMenu` (Buffer.cpp:349): a picked language is never replaced by the file
	/// name or content rules. A language restored from a session counts as picked (LANG-USER-1).
	private var isLanguagePicked = false
	/// Notepad++'s `_isPinned`, `_isRTL` and `_individualTabColour`, carried through a session
	/// round trip; the tab bar grows their commands in a later milestone.
	public private(set) var isPinned = false
	public private(set) var isRTL = false
	public private(set) var individualTabColour = -1
	/// `_isUntitledTabRenamed`: written only for an untitled tab the user renamed.
	public private(set) var isUntitledTabRenamed = false
	/// The session's per-view values this build has no engine for yet: the wrap and horizontal scroll
	/// state and the Document Map position. They are carried through a restore and a capture so a
	/// value Tessera does not itself change is never lost (Parameters.cpp:3517-3536).
	public struct SessionMapMetadata: Equatable, Sendable {
		public var firstVisibleDisplayLine: Int64 = -1
		public var firstVisibleDocLine: Int64 = -1
		public var lastVisibleDocLine: Int64 = -1
		public var nbLine: Int64 = -1
		public var higherPos: Int64 = -1
		public var width: Int64 = -1
		public var height: Int64 = -1
		public var wrapIndentMode: Int64 = -1
		public var kByteInDoc: Int64 = 512
		public var isWrap = false

		public init() {}

		public init(_ position: NPCSessionMapPosition) {
			firstVisibleDisplayLine = position.firstVisibleDisplayLine
			firstVisibleDocLine = position.firstVisibleDocLine
			lastVisibleDocLine = position.lastVisibleDocLine
			nbLine = position.nbLine
			higherPos = position.higherPos
			width = position.width
			height = position.height
			wrapIndentMode = position.wrapIndentMode
			kByteInDoc = position.kByteInDoc
			isWrap = position.isWrap
		}

		public var facadeValue: NPCSessionMapPosition {
			let position = NPCSessionMapPosition()
			position.firstVisibleDisplayLine = firstVisibleDisplayLine
			position.firstVisibleDocLine = firstVisibleDocLine
			position.lastVisibleDocLine = lastVisibleDocLine
			position.nbLine = nbLine
			position.higherPos = higherPos
			position.width = width
			position.height = height
			position.wrapIndentMode = wrapIndentMode
			position.kByteInDoc = kByteInDoc
			position.isWrap = isWrap
			return position
		}
	}

	public struct SessionViewMetadata: Equatable, Sendable {
		/// 1 unless the view wraps; `wrapCount` is the number of wrapped segments.
		public var scrollWidth: Int64 = 1
		public var offset: Int64 = 0
		public var wrapCount: Int64 = 0
		public var map = SessionMapMetadata()

		public init() {}

		public init(scrollWidth: Int64, offset: Int64, wrapCount: Int64, map: SessionMapMetadata) {
			self.scrollWidth = scrollWidth
			self.offset = offset
			self.wrapCount = wrapCount
			self.map = map
		}
	}

	/// What the session stored for each view this buffer was restored into.
	private var viewMetadata: [EditorViewID: SessionViewMetadata] = [:]

	public func sessionViewMetadata(in view: EditorViewID) -> SessionViewMetadata {
		viewMetadata[view] ?? SessionViewMetadata()
	}

	public func setSessionViewMetadata(_ metadata: SessionViewMetadata, in view: EditorViewID) {
		viewMetadata[view] = metadata
	}

	/// The file's last-write time as FILETIME ticks, which a session stores verbatim
	/// (`originalFileLastModifTimestamp`, Parameters.cpp:4877-4878).
	public private(set) var sessionFileTime: UInt64 = 0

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
	/// `EolType::osdefault` (Parameters.h:498) is this system's line ending: CR LF in the Windows build
	/// (NppConstants.h:175), LF on macOS (ENC-EOL-1). It also applies to a file with no line break.
	public static let newDocumentEOL = EOLType.unix

	public var isUntitled: Bool { fileURL == nil }

	/// `Buffer::_needLexing`: the document has not been styled since its text last changed. Styling
	/// belongs to the document, so a tab switch back to an already styled buffer needs none
	/// (`ScintillaEditView::bufferUpdated`'s BufferChangeLexing step, ScintillaEditView.cpp:2462-2469).
	public private(set) var needsLexing = true

	/// The language and appearance this buffer's document was last set up for: its lexer, keyword
	/// sets, substyles and properties.
	///
	/// The lexer belongs to the Scintilla document, not to the view that shows it:
	/// `ScintillaBase::DocumentLexState()` answers from `pdoc` (ScintillaBase.cxx:642-647), and
	/// SCI_SETILEXER, SCI_SETKEYWORDS and SCI_SETPROPERTY all write there. So this record is per
	/// document; the colours are per view, and each pane keeps its own record of those.
	private(set) var appliedStyling: LanguageStyling?

	/// The view that runs document commands for this buffer: a pane showing it, whose editor holds
	/// the same document without a swap, or the store's hidden scratch view otherwise (Notepad++'s
	/// `_pscratchTilla`, Buffer.cpp:841-847).
	public var editor: Editor { store.editor(showing: self) ?? store.editor(for: self) }

	/// True when the document holds no byte at all (SCI_GETLENGTH), which is what the close and open
	/// rules ask; reading `text` would copy the whole document to answer it.
	public var isEmpty: Bool { editor.length == 0 }

	/// `SCI_GETREADONLY`, which belongs to the document: closing a clone never changes it.
	public var isReadOnly: Bool { editor.isReadOnly }

	/// True while the document differs from its save point, or while a change outside the document
	/// marked it unsaved. The tab title's asterisk and every close prompt read this.
	public var isDirty: Bool { isSavePointDirty || isMarkedDirty || editor.documentIsModified }

	/// Open replaces this buffer when it is the target view's only tab: untitled, unmodified, empty
	/// (VIEW-OPEN-1 step 3, Notepad_plus.cpp:4931-4952).
	public var canBeReplacedByOpen: Bool { isUntitled && !isDirty && isEmpty }

	public var text: Data { editor.text }

	/// `SCI_CANUNDO`, which the encoding prompts ask about (NppCommands.cpp:3055).
	public var canUndo: Bool { editor.send(Sci.SCI_CANUNDO) != 0 }

	init(
		id: Int, store: BufferStore, document: NPEDocument, name: String, fileURL: URL?,
		encoding: EncodingState, eol: EOLType, isLargeFile: Bool, isFileReadOnly: Bool = false,
		diskModificationDate: Date? = nil, diskModificationTicks: UInt64 = 0,
		fileBinding: FileIdentity.Binding = .unknown, languageName: String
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
		self.sessionFileTime = diskModificationTicks
		self.fileBinding = fileBinding
		self.languageName = languageName
	}

	// MARK: - Loading

	/// File > Reload from Disk (ENC-RELOAD-1). A dirty buffer asks first; the reload then starts from
	/// the buffer's own code page (Buffer.cpp:1095), so a chosen code page survives.
	public func reloadFromDisk(options: NPCLoadOptions, prompts: BufferPrompts) async throws {
		guard fileURL != nil else { throw BufferError.untitledHasNoFile }
		if isDirty, await !prompts.reloadLosingChanges() {
			return
		}
		// The buffer may have been closed while the question was open; its document is released then
		// and nothing may touch it.
		guard store.isOpen(self) else { return }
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

		// NppIO.cpp:606-637: every view showing the buffer saves its position before the reload and
		// restores it afterwards, so a reload does not send the caret and the scroll to the top.
		let panes = store.panes(showing: self)
		for pane in panes {
			pane.savePosition(of: self)
		}

		// The load lifts a read-only flag for its duration and puts it back; the loaded file's own
		// attribute is the file's flag afterwards, beside the user's. A failed load leaves both untouched.
		try editor.loadDocument(loaded.documentBytes)
		isFileReadOnly = loaded.isReadOnly
		applyReadOnly()
		fileURL = url
		name = url.lastPathComponent
		fileStatus = .regular
		let identity = store.fileProbe.identity(url)
		diskModificationDate = identity.modificationDate
		sessionFileTime = identity.modificationTicks ?? 0
		fileBinding = identity.binding
		// A reload keeps the buffer's language (`reloadBuffer` passes it in, Buffer.cpp:1097).
		encoding = EncodingState(
			uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM)
		setEOL(loaded.detectedEOL == .unknown ? Self.newDocumentEOL : loaded.detectedEOL)
		isMarkedDirty = false
		isSavePointDirty = false
		// The text was replaced, so the document needs styling again; a showing view does it now.
		needsLexing = true
		for pane in panes {
			pane.contentWasReloaded(of: self)
		}
		store.notifyChange()
	}

	// MARK: - Saving

	/// Writes to the buffer's file. A read-only file routes to Save As, as in Notepad++.
	public var needsSaveAs: Bool { fileURL == nil || isReadOnly }

	public func save() throws {
		guard let url = fileURL else { throw BufferError.untitledHasNoFile }
		guard !isReadOnly else { throw BufferError.readOnly }
		try requireBoundFile(at: url)
		// The same check again right before the write, so a change made while the temporary file was
		// written is still found.
		try save(to: url, replace: nil, beforeWriting: { try self.requireBoundFile(at: url) })
	}

	/// VIEW-EXT-1's safety addition: Save writes only to the file the buffer was bound to. A path that
	/// now resolves to another device or inode, to nothing where a file was recorded, or to a file
	/// where a deletion was recorded, is an external change: the status is recorded as the activation
	/// check would record it (a deletion binds the buffer to "absent", a replacement does not move
	/// the binding) and nothing is written. Where a deletion was recorded, any directory entry at the
	/// path counts as a file, a dangling symbolic link included: `stat` follows the link and reads
	/// absent, `lstat` sees the entry.
	private func requireBoundFile(at url: URL) throws {
		let identity = store.fileProbe.identity(url)
		var entry = stat()
		switch (fileBinding, identity.binding) {
		case (.absent, .absent) where lstat(url.path, &entry) == 0:
			_ = checkFileState()
			fileStatus = .modified
			store.notifyChange()
		case (.unknown, _), (_, .unknown), (.absent, .absent):
			return
		case let (.file(bound), .file(current)) where bound == current:
			return
		case (.file, .absent):
			_ = checkFileState()
		case (.file, .file), (.absent, .file):
			_ = checkFileState()
			fileStatus = .modified
			store.notifyChange()
		}
		throw BufferError.fileChangedOnDisk(path: url.path)
	}

	/// Writes the document to `url` and makes it the buffer's file.
	public func save(to url: URL) throws {
		try save(to: url, replace: nil)
	}

	/// `replace` exists for the test that has to reach the replacement's failure path;
	/// `beforeWriting` is Save's binding check, run again by the write just before the file changes.
	func save(
		to url: URL, replace: DocumentIO.ReplaceOperation?,
		beforeWriting: (() throws -> Void)? = nil
	) throws {
		// A failed save leaves the original untouched and the buffer dirty: the error is thrown
		// before any state changes.
		let documentBytes = editor.text
		try DocumentIO.save(
			documentBytes: documentBytes, uniMode: encoding.uniMode, codePage: encoding.codePage,
			to: url, replace: replace, beforeWriting: beforeWriting)

		fileURL = url
		name = url.lastPathComponent
		// The saved file's own attributes decide the file's flag from now on (Buffer.cpp:1712,
		// 1730-1731): Save As onto a writable file lifts the file's read-only state, and Save As onto a
		// read-only file keeps it. The user's flag is not touched (saveBuffer never sets it).
		let identity = store.fileProbe.identity(url)
		isFileReadOnly = identity.isReadOnly
		applyReadOnly()
		fileStatus = .regular
		diskModificationDate = identity.modificationDate
		sessionFileTime = identity.modificationTicks ?? 0
		fileBinding = identity.binding
		// `setFileName` asks for the language by the new name, then `saveBuffer` by the saved text
		// while that is still plain text (Buffer.cpp:345-359, 1712-1724); a picked language stays.
		if !isLanguagePicked {
			changeLanguage(
				to: store.languageName(
					forFileNamed: name, firstBytes: documentBytes, isLargeFile: isLargeFile))
		}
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
	/// when the **status** changed, so the caller reacts once per status change; a read-only attribute
	/// change is recorded and shown, but does not ask anything again (`notifyBufferChanged` acts on
	/// BufferChangeStatus only, Notepad_plus.cpp:6822).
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
			sessionFileTime = 0
			fileBinding = .absent
			store.notifyChange()
			return true
		}

		if fileStatus == .deleted {
			// The document has returned from its grave (Buffer.cpp:512-527).
			isFileReadOnly = identity.isReadOnly
			applyReadOnly()
			fileStatus = .modified
			diskModificationDate = identity.modificationDate
			sessionFileTime = identity.modificationTicks ?? 0
			store.notifyChange()
			return true
		}

		var changed = false
		var statusChanged = false
		if identity.isReadOnly != isFileReadOnly {
			isFileReadOnly = identity.isReadOnly
			applyReadOnly()
			changed = true
		}
		// Only the last-write time is compared (Buffer.cpp:521-541), in FILETIME's 100 ns ticks when
		// both sides have them: a `Date` cannot hold a 100 ns value, and a session stores exactly that.
		let diskChanged: Bool
		if let ticks = identity.modificationTicks, sessionFileTime != 0 {
			diskChanged = ticks != sessionFileTime
		} else {
			diskChanged = identity.modificationDate != diskModificationDate
		}
		if diskChanged {
			diskModificationDate = identity.modificationDate
			sessionFileTime = identity.modificationTicks ?? 0
			fileStatus = .modified
			changed = true
			statusChanged = true
		}
		if changed {
			store.notifyChange()
		}
		return statusChanged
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
			guard store.isOpen(self) else { return }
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
		guard store.isOpen(self) else { return }
		guard !isDirty else { return }

		applyEncoding(mode: .utf8NoBOM, codePage: codePage)
		guard fileURL != nil else { return }
		try reload(options: options, forcedCodePage: codePage, autodetect: false)
	}

	/// The two prompts of NppCommands.cpp:3036-3089 and 3140-3146, in Notepad++'s order. The save
	/// acts on this buffer, never on whichever tab happens to be active.
	private func confirmEncodingChange(_ prompts: BufferPrompts) async throws -> Bool {
		if isDirty {
			guard await prompts.saveCurrentModification() else { return false }
			guard store.isOpen(self) else { return false }
			guard try await prompts.save(self) else { return false }
			guard store.isOpen(self) else { return false }
			editor.send(Sci.SCI_EMPTYUNDOBUFFER)
		}
		if canUndo {
			guard await prompts.loseUndoAbility() else { return false }
			guard store.isOpen(self) else { return false }
		}
		return true
	}

	/// Encoding > Convert to … (NppCommands.cpp:3203-3430): convert the text, then empty the undo
	/// history and mark the save point itself dirty, so typing and undoing back to the conversion
	/// still leaves the buffer dirty.
	public func convert(to mode: UniMode, ansiCodePage: Int) throws {
		guard !isReadOnly else { throw BufferError.readOnly }
		guard mode != .ansi else { return }  // Convert to ANSI is disabled (ENC-SYS-1)
		// A mode the buffer already records changes nothing.
		guard mode != encoding.uniMode else { return }
		let editor = self.editor

		if encoding.codePage != -1 {
			// The document is already UTF-8; only the recorded mode changes.
			applyEncoding(mode: mode, codePage: -1)
		} else {
			let wasANSI = encoding.uniMode == .ansi || encoding.uniMode == .ascii7Bit
			if wasANSI {
				// The document holds ANSI bytes: decode them into UTF-8 text, which is what
				// Notepad++'s cut-and-paste through Scintilla's UTF-8 code page achieves.
				let utf8 = try DocumentIO.documentBytes(fromBytes: editor.text, codePage: ansiCodePage)
				try editor.loadDocument(utf8)
				// The text was replaced: the document needs styling again, and the views showing it
				// restyle now rather than on the next tab switch.
				needsLexing = true
				for pane in store.panes(showing: self) {
					pane.contentWasReloaded(of: self)
				}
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

	// MARK: - Snapshot and session metadata

	/// The bytes of a snapshot payload: the document in the buffer's own UniMode, with
	/// `uniUTF8_NoBOM` written as ANSI so Scintilla's bytes are copied and a code page is converted
	/// back (Buffer.cpp:1302-1384). That is exactly `saveBuffer`'s encoding decision.
	public func snapshotPayloadBytes() throws -> Data {
		try DocumentIO.fileBytes(
			documentBytes: editor.text, uniMode: encoding.uniMode, codePage: encoding.codePage)
	}

	/// The text changed: the next snapshot moment has something to write.
	public func markChangedSinceSnapshot() {
		hasChangedSinceSnapshot = true
	}

	/// A payload now holds this buffer's text (Buffer.cpp:1402).
	public func markSnapshotWritten() {
		hasChangedSinceSnapshot = false
	}

	/// Records where this buffer's snapshot payload lives; nil when it has none.
	public func setBackupFilePath(_ path: String?) {
		backupFilePath = path
		store.notifyChange()
	}

	/// Restored from a snapshot payload: the document differs from the file on disk, so the buffer is
	/// dirty from the start (VIEW-LAUNCH-1, `buf->setDirty(true)` at NppIO.cpp:2634).
	public func markRestoredFromSnapshot() {
		isMarkedDirty = true
		store.notifyChange()
	}

	/// Restored from a session whose `encoding` attribute named a code page (Parameters.cpp:4872).
	public func adoptSessionCodePage(_ codePage: Int) {
		guard codePage != -1, codePage != encoding.codePage else { return }
		encoding = EncodingState(
			uniMode: encoding.uniMode, codePage: codePage, hasBOM: encoding.hasBOM)
		store.notifyChange()
	}

	/// Restored from a session: the language it stored, by its `langs.xml` name. It counts as picked
	/// (LANG-USER-1).
	public func setLanguageName(_ name: String) {
		isLanguagePicked = true
		changeLanguage(to: name)
	}

	/// Restored from a session: the user's read-only flag (`userReadOnly`, Parameters.cpp:4874;
	/// `setUserReadOnly`, NppIO.cpp:2610 and 2753, without the full-read-only modes of M7).
	public func setUserReadOnly(_ isReadOnly: Bool) {
		isUserReadOnly = isReadOnly
		applyReadOnly()
	}

	/// SCI_SETREADONLY from both flags: `Buffer::isReadOnly` (Buffer.h:238), which
	/// `ScintillaEditView::bufferUpdated` sends on every read-only change (ScintillaEditView.cpp:2478).
	private func applyReadOnly() {
		editor.isReadOnly = isFileReadOnly || isUserReadOnly
	}

	/// Restored from a session whose `lang` does not read back as the language it restored, or nil.
	/// Set after `setLanguageName`, which clears it when the language changes.
	public func setUnreadSessionLanguage(_ name: String?) {
		unreadSessionLanguage = name
	}

	/// A new language for the document: every view showing it is set up again now, not on the next
	/// tab switch (`BufferChangeLanguage`, ScintillaEditView::bufferUpdated, ScintillaEditView.cpp:2457-2461).
	private func changeLanguage(to name: String) {
		guard name != languageName else { return }
		languageName = name
		unreadSessionLanguage = nil
		for pane in store.panes(showing: self) {
			pane.languageDidChange(of: self)
		}
		store.notifyChange()
	}

	/// Restored from a session: the FILETIME halves it stored, kept as ticks so a round trip is exact.
	public func setSessionFileTime(_ ticks: UInt64) {
		sessionFileTime = ticks
		// A FILETIME pair with the high bit set names no date; the ticks themselves are still kept.
		diskModificationDate = try? NPCSession.dateFromFileTime(
			low: UInt32(truncatingIfNeeded: ticks & 0xFFFF_FFFF),
			high: UInt32(truncatingIfNeeded: ticks >> 32))
	}

	/// Restored from a session: the tab's pinned, RTL and colour state (VIEW-LAUNCH-1).
	public func setTabState(isPinned pinned: Bool, isRTL rtl: Bool, colour: Int) {
		isPinned = pinned
		isRTL = rtl
		individualTabColour = colour
	}

	/// An untitled tab that was renamed keeps its name across a session round trip.
	public func setUntitledTabRenamed(_ renamed: Bool) {
		isUntitledTabRenamed = renamed
	}

	/// A test reaches the large-file rule without a 200 MB file (Buffers.cpp:1292).
	func markLargeFileForTesting() {
		isLargeFile = true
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

	/// Records that the document has been styled, which is what lets a tab switch skip re-lexing.
	func markRestyled() {
		needsLexing = false
	}

	/// Records what this document is now set up for, so showing it again sets up nothing.
	func markStyled(_ styling: LanguageStyling) {
		appliedStyling = styling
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
