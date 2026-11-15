import AppKit
import Foundation
import NppEngine
import NppCore

/// Which of the workspace's two editor views a tab belongs to: main = 0, sub = 1
/// (`MAIN_VIEW`/`SUB_VIEW`, Notepad_plus.h).
public enum EditorViewID: Int, CaseIterable, Sendable, Hashable {
	case main = 0
	case sub = 1

	public var other: EditorViewID { self == .main ? .sub : .main }
}

/// Owns every buffer, and so every Scintilla document, for the life of the app (ADR 0004).
///
/// A buffer is referenced by each view that has a tab for it (VIEW-REF-1,
/// `Buffer::addReference`/`removeReference`, Buffer.cpp:748-772). Showing a buffer is
/// `SCI_SETDOCPOINTER`, done by the store's two view panes; the store alone creates documents
/// (`SCI_CREATEDOCUMENT`) and releases them (`SCI_RELEASEDOCUMENT`), and only after detaching them
/// from every view. The per-view caret, scroll and fold state of each reference lives here too.
///
/// Notepad++ does the loading, saving and document creation of buffers no view shows in a hidden
/// scratch view (`_pscratchTilla`, Buffer.cpp:841-847); this store does the same, with undo
/// collection off.
@MainActor
public final class BufferStore {
	public private(set) var buffers: [Buffer] = []

	/// The hidden view that creates documents and runs their commands when no pane shows them.
	public let scratch: Editor

	/// Notepad++'s languages and styles, light and dark (ADR 0009).
	public let languageStyles: LanguageStyles

	/// Which styles file colours the views. A change sets every view that shows a buffer up again
	/// (STYLE-APPEAR-1).
	public var appearance: Appearance = .light {
		didSet {
			guard appearance != oldValue else { return }
			for pane in panes {
				pane.appearanceDidChange()
			}
		}
	}

	/// Load settings: auto-detection on, and the default code page the first macOS preferred language
	/// implies (ENC-SYS-1). Preferences override both in M7.
	public var loadOptions: NPCLoadOptions

	/// The file-system answers the external-change check and the open path ask. Tests replace it.
	public var fileProbe: FileProbe = .system
	/// The one seam a test races loads and saves through, called at each `DocumentIO.Step` (hardening
	/// K7); nil in the app.
	var ioStep: DocumentIO.StepHook?

	/// Whether two paths are the same file when only their case differs: the volume's answer, unless
	/// a test states it. Notepad++ compares case-insensitively because Windows volumes do, so this
	/// is the macOS equivalent of that assumption (VIEW-OPEN-1 step 1).
	public var comparesCaseInsensitively: (URL) -> Bool = DocumentPath.comparesCaseInsensitively

	/// Which views are on screen. The untitled numbering skips the untitled buffers only a hidden
	/// view holds (`nextUntitledNewNumber`, Buffer.cpp:1755-1757).
	public var isViewVisible: (EditorViewID) -> Bool = { _ in true }

	/// Called after any change a view should reflect: a rename, an encoding, an EOL, a new tab.
	public var onChange: (() -> Void)?

	/// Called for every document this store drops its reference to, so a test can prove that a document
	/// was released instead of leaked (VIEW-REF-1). Nil in the app.
	var didReleaseDocument: ((NPEDocument) -> Void)?

	/// Notepad++'s untitled names are "new N" (Buffer.h:72, `UNTITLED_STR`).
	public static let untitledPrefix = "new "

	/// A test seam for the close path's "the replacement buffer could not be made" failure
	/// (VIEW-CLOSE-1 step 6), which no ordinary document operation can provoke.
	var failsUntitledCreation = false

	private var nextID = 1
	private var references: [Buffer.ID: Set<EditorViewID>] = [:]
	private var viewStates: [EditorViewID: [Buffer.ID: EditorViewState]] = [:]
	private var scratchBuffer: Buffer?
	private var panes: [EditorPane] = []

	/// Fails when the engine cannot create the scratch view, which the window then reports.
	/// `modelsDirectory` holds `langs.model.xml`, `stylers.model.xml` and `DarkModeDefault.xml`.
	public init?(modelsDirectory: URL, loadOptions: NPCLoadOptions? = nil) {
		guard let scratch = Editor() else { return nil }
		self.scratch = scratch
		self.languageStyles = LanguageStyles.load(from: modelsDirectory)
		if let loadOptions {
			self.loadOptions = loadOptions
		} else {
			let options = NPCLoadOptions()
			options.defaultCodePage = DefaultCodePage.current
			self.loadOptions = options
		}
		scratch.isUndoCollectionEnabled = false
	}

	// MARK: - Lookup

	public func buffer(id: Buffer.ID) -> Buffer? {
		buffers.first { $0.id == id }
	}

	/// Whether this store still holds the buffer. Every rule that awaits an answer re-checks it: a
	/// buffer closed while its question was open has no document left to touch.
	public func isOpen(_ buffer: Buffer) -> Bool {
		buffers.contains { $0 === buffer }
	}

	/// VIEW-OPEN-1 step 1: the buffer for a path already open, comparing canonical paths and
	/// folding case only when the volume ignores case (`_wcsicmp` on Windows, Buffer.cpp:2468-2482).
	public func buffer(forURL url: URL) -> Buffer? {
		let caseInsensitive = comparesCaseInsensitively(url)
		return buffers.first { buffer in
			guard let fileURL = buffer.fileURL else { return false }
			return DocumentPath.same(fileURL, url, caseInsensitive: caseInsensitive)
		}
	}

	// MARK: - Creating buffers

	/// Notepad++'s untitled name in a session entry, or nil when the entry names a file.
	///
	/// A session stores `new 1` for an untitled buffer and a full path for a file; a path always has
	/// a separator (`/`, `\\`) or a drive colon, so the pattern is unambiguous.
	public static func untitledName(forSessionName name: String) -> String? {
		guard name.hasPrefix(untitledPrefix),
			!name.contains("/"), !name.contains("\\"), !name.contains(":")
		else {
			return nil
		}
		let number = name.dropFirst(untitledPrefix.count)
		guard !number.isEmpty, number.allSatisfy({ $0.isNumber }) else { return nil }
		return name
	}

	/// A buffer restored from a snapshot payload under its untitled name: it has no file, so Save
	/// asks for a path and nothing checks the disk (VIEW-LAUNCH-1).
	@discardableResult
	public func openUntitledBuffer(
		named name: String, contents: Data, options: NPCLoadOptions
	) throws -> Buffer {
		let loaded = try DocumentIO.load(
			data: contents, url: URL(fileURLWithPath: name), options: options)
		return try makeBuffer(
			name: name, fileURL: nil,
			encoding: EncodingState(
				uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM),
			eol: loaded.detectedEOL == .unknown ? Buffer.newDocumentEOL : loaded.detectedEOL,
			isLargeFile: loaded.isLargeFile, isReadOnly: false,
			documentBytes: loaded.documentBytes, leadingBytes: loaded.leadingBytes)
	}

	/// Drops a buffer nothing references: a restore that could not finish must not leave a document
	/// in the store that no view shows and no one can reach.
	func discard(_ buffer: Buffer) {
		guard references(of: buffer).isEmpty else { return }
		release(buffer)
	}

	/// A new empty document, numbered the way Notepad++ numbers untitled buffers.
	@discardableResult
	public func newUntitledBuffer() throws -> Buffer {
		if failsUntitledCreation {
			throw BufferError.engineUnavailable
		}
		let buffer = try makeBuffer(
			name: "\(Self.untitledPrefix)\(nextUntitledNumber())", fileURL: nil,
			encoding: EncodingState(
				uniMode: Buffer.newDocumentUniMode, codePage: -1, hasBOM: false),
			eol: Buffer.newDocumentEOL, isLargeFile: false, isReadOnly: false)
		return buffer
	}

	/// Opens a file the way Notepad++ does: encoding detection in NppCore, the document bytes in a
	/// new Scintilla document, the buffer's metadata from the load result. The caller checks for an
	/// already-open path first (VIEW-OPEN-1 step 1).
	@discardableResult
	public func openBuffer(url: URL, options: NPCLoadOptions? = nil) throws -> Buffer {
		let standardized = url.standardizedFileURL
		let loaded = try DocumentIO.load(
			url: standardized, options: options ?? loadOptions, step: ioStep)
		return try makeBuffer(
			name: loaded.url.lastPathComponent,
			fileURL: loaded.url,
			encoding: EncodingState(
				uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM),
			// loadFileData fills a missing line break with the new-document default (Buffer.cpp:246).
			eol: loaded.detectedEOL == .unknown ? Buffer.newDocumentEOL : loaded.detectedEOL,
			isLargeFile: loaded.isLargeFile,
			isReadOnly: loaded.isReadOnly,
			documentBytes: loaded.documentBytes,
			leadingBytes: loaded.leadingBytes,
			diskIdentity: fileProbe.identity(standardized), binding: loaded.binding)
	}

	/// A buffer for a session entry whose bytes did not come from the file itself: a snapshot payload
	/// that stands in for the file (VIEW-LAUNCH-1). The buffer keeps the file's own path and name, so
	/// recovery never writes the payload back to disk under a different name.
	@discardableResult
	public func openBuffer(url: URL, contents: Data, options: NPCLoadOptions) throws -> Buffer {
		let standardized = url.standardizedFileURL
		let loaded = try DocumentIO.load(data: contents, url: standardized, options: options)
		return try makeBuffer(
			name: loaded.url.lastPathComponent,
			fileURL: loaded.url,
			encoding: EncodingState(
				uniMode: loaded.uniMode, codePage: loaded.codePage, hasBOM: loaded.hasBOM),
			eol: loaded.detectedEOL == .unknown ? Buffer.newDocumentEOL : loaded.detectedEOL,
			isLargeFile: loaded.isLargeFile,
			isReadOnly: loaded.isReadOnly,
			documentBytes: loaded.documentBytes,
			leadingBytes: loaded.leadingBytes,
			diskIdentity: fileProbe.identity(standardized), binding: loaded.binding)
	}

	private func makeBuffer(
		name: String, fileURL: URL?, encoding: EncodingState, eol: EOLType, isLargeFile: Bool,
		isReadOnly: Bool, documentBytes: Data? = nil, leadingBytes: Data? = nil,
		diskIdentity: FileIdentity = FileIdentity(exists: false, modificationDate: nil, isReadOnly: false),
		binding: FileBinding = .unknown
	) throws -> Buffer {
		let document: NPEDocument
		do {
			document = try scratch.createDocument(largeFile: isLargeFile)
		} catch {
			throw BufferError.engineUnavailable
		}
		let buffer = Buffer(
			id: nextID, store: self, document: document, name: name, fileURL: fileURL,
			encoding: encoding, eol: eol, isLargeFile: isLargeFile, isFileReadOnly: isReadOnly,
			diskModificationDate: diskIdentity.modificationDate,
			diskModificationTicks: diskIdentity.modificationTicks ?? 0,
			fileBinding: binding,
			languageName: languageName(
				forFileNamed: name, firstBytes: leadingBytes, isLargeFile: isLargeFile))

		// The document's own settings, before any byte arrives: one code page (UTF-8) for its whole
		// life (ADR 0006) and the buffer's EOL break. The buffer joins the store only once the
		// document took the bytes: a load the engine refuses must leave no buffer, no reference and no
		// document behind, or the failed path would answer with an empty phantom buffer and every
		// retry with it (VIEW-OPEN-1).
		attachScratch(to: buffer)
		do {
			scratch.send(Sci.SCI_SETCODEPAGE, wParam: Sci.SC_CP_UTF8)
			scratch.send(Sci.SCI_SETEOLMODE, wParam: eol.scintillaEOLMode)
			if let documentBytes {
				scratch.isReadOnly = false
				try scratch.loadDocument(documentBytes)
				scratch.isReadOnly = isReadOnly
			} else {
				scratch.isReadOnly = isReadOnly
			}
		} catch {
			// Roll back both references the attempt took: the scratch view's, and the store's one.
			scratch.attach(nil)
			scratchBuffer = nil
			scratch.release(document)
			didReleaseDocument?(document)
			throw error
		}
		if isLargeFile {
			// Buffer.cpp:983-991 turns word wrap off for a large document.
			scratch.send(Sci.SCI_SETWRAPMODE, wParam: Sci.SC_WRAP_NONE)
		}
		buffers.append(buffer)
		nextID += 1
		return buffer
	}

	/// The language a file gets from its name and content (Buffer::setFileName, Buffer.cpp:311-362).
	/// `content` is passed whole, as upstream does: the first load block on open (Buffer.cpp:2278),
	/// the whole saved document on save (:1583-1584, 1718). A large file is plain text, and its
	/// content is never examined (Buffer.cpp:350-354, 2274-2278).
	func languageName(forFileNamed name: String, firstBytes content: Data?, isLargeFile: Bool) -> String {
		guard !isLargeFile else { return LanguageStyles.plainText }
		return languageStyles.languageName(forFileName: name, firstBytes: content)
	}

	/// The lowest free number for an untitled buffer (Buffer.cpp:1747-1795): the lowest number from 1
	/// that no untitled buffer holds. An untitled buffer only a hidden view holds does not reserve its
	/// number, so the visible view can take it (`nextUntitledNewNumber`, Buffer.cpp:1755-1757).
	public func nextUntitledNumber() -> Int {
		let used = buffers
			.filter { buffer in
				guard buffer.isUntitled else { return false }
				let views = references(of: buffer)
				return views.isEmpty || views.contains { isViewVisible($0) }
			}
			.compactMap { buffer -> Int? in
				let name = buffer.name
				guard name.hasPrefix(Self.untitledPrefix) else { return nil }
				return Int(name.dropFirst(Self.untitledPrefix.count))
			}
		var candidate = 1
		while used.contains(candidate) {
			candidate += 1
		}
		return candidate
	}

	// MARK: - References (VIEW-REF-1)

	public func references(of buffer: Buffer) -> Set<EditorViewID> {
		references[buffer.id] ?? []
	}

	/// Records that `view` now has a tab for `buffer` (`FileManager::addBufferReference`).
	public func addReference(_ buffer: Buffer, in view: EditorViewID) {
		references[buffer.id, default: []].insert(view)
	}

	/// Drops one view's reference. When it was the last one the document is detached from every view
	/// — the panes and the scratch view — and then released (`FileManager::closeBuffer`,
	/// Buffer.cpp:926-939).
	public func removeReference(_ buffer: Buffer, from view: EditorViewID) {
		var views = references[buffer.id] ?? []
		views.remove(view)
		if views.isEmpty {
			release(buffer)
		} else {
			references[buffer.id] = views
		}
	}

	private func release(_ buffer: Buffer) {
		for pane in panes where pane.buffer === buffer {
			pane.detach()
		}
		if scratchBuffer === buffer {
			scratch.documentOwner = nil
			scratch.attach(nil)
			scratchBuffer = nil
		}
		scratch.release(buffer.document)
		didReleaseDocument?(buffer.document)
		buffers.removeAll { $0 === buffer }
		references[buffer.id] = nil
		viewStates[.main]?[buffer.id] = nil
		viewStates[.sub]?[buffer.id] = nil
		notifyChange()
	}

	// MARK: - Panes and per-view state

	func register(_ pane: EditorPane) {
		panes.append(pane)
	}

	/// The view commands run against: the scratch view, attached to this buffer's document while it
	/// is used. Attaching is `SCI_SETDOCPOINTER`, which leaves the document's text, undo, save point
	/// and read-only flag untouched.
	public func editor(for buffer: Buffer) -> Editor {
		attachScratch(to: buffer)
		return scratch
	}

	/// The editor of a pane showing `buffer`, if one does. Its view holds the same document, so a
	/// document command sent there needs no `SCI_SETDOCPOINTER` — which matters inside a notification,
	/// where re-attaching the scratch view on every message would swap documents per keystroke.
	public func editor(showing buffer: Buffer) -> Editor? {
		panes.first { $0.buffer === buffer }?.editor
	}

	/// Every pane showing `buffer`, which is what a reload saves and restores the position of
	/// (NppIO.cpp:606-637).
	func panes(showing buffer: Buffer) -> [EditorPane] {
		panes.filter { $0.buffer === buffer }
	}

	private func attachScratch(to buffer: Buffer) {
		guard scratchBuffer !== buffer else { return }
		// A released document is refused and the view keeps the one it showed (Editor.attach), so the
		// owner stays the buffer of that document.
		guard scratch.attach(buffer.document) else { return }
		scratch.documentOwner = buffer
		scratchBuffer = buffer
	}

	/// The state this view had for this buffer, or nil when the view has not shown it yet.
	public func viewState(for buffer: Buffer, in view: EditorViewID) -> EditorViewState? {
		viewStates[view]?[buffer.id]
	}

	public func setViewState(_ state: EditorViewState, for buffer: Buffer, in view: EditorViewID) {
		viewStates[view, default: [:]][buffer.id] = state
	}

	/// Copies the source view's state to the destination, which is what a move does so the caret and
	/// scroll position survive the trip (Notepad_plus.cpp:5215-5225).
	public func copyViewState(of buffer: Buffer, from source: EditorViewID, to destination: EditorViewID) {
		if let state = viewState(for: buffer, in: source) {
			setViewState(state, for: buffer, in: destination)
		}
	}

	public func notifyChange() {
		onChange?()
	}
}
