import AppKit
import Foundation
import NppCore

/// Notepad++'s *Auto-detection* setting (Parameters.cpp:6169-6196), whose value is one of nine
/// strings in `config.xml`. It is a Tessera setting until preferences arrive in M7.
///
/// | Value | Scope | Silent reload | Scroll to end |
/// |---|---|---|---|
/// | `no` | off | | |
/// | `yes` (default) | current file of each visible view | no | no |
/// | `auto` | current | yes | no |
/// | `Update2End` | current | no | yes |
/// | `autoUpdate2End` | current | yes | yes |
/// | `…Old` | all open files | as above | as above |
public enum AutoDetection: String, CaseIterable, Sendable {
	case no = "no"
	case yes = "yes"
	case auto = "auto"
	case updateToEnd = "Update2End"
	case autoUpdateToEnd = "autoUpdate2End"
	case yesOld = "yesOld"
	case autoOld = "autoOld"
	case updateToEndOld = "Update2EndOld"
	case autoUpdateToEndOld = "autoUpdate2EndOld"

	public static let `default` = AutoDetection.yes

	public var isEnabled: Bool { self != .no }

	/// The `…Old` values check every open file (`cdEnabled4AllFiles`).
	public var checksAllBuffers: Bool {
		switch self {
		case .yesOld, .autoOld, .updateToEndOld, .autoUpdateToEndOld: true
		default: false
		}
	}

	/// `cdAutoUpdate`: a clean buffer is reloaded without asking.
	public var silentlyReloads: Bool {
		switch self {
		case .auto, .autoUpdateToEnd, .autoOld, .autoUpdateToEndOld: true
		default: false
		}
	}

	/// `cdGo2end`: after a reload the view scrolls to the end.
	public var scrollsToEnd: Bool {
		switch self {
		case .updateToEnd, .autoUpdateToEnd, .updateToEndOld, .autoUpdateToEndOld: true
		default: false
		}
	}
}

/// The answer to *Save file "<name>"?* (VIEW-CLOSE-1 step 2).
public enum SaveDecision: Sendable, Equatable {
	case save
	case discard
	case cancel
}

/// The answer to the same question when more than one buffer is dirty: Notepad++ adds *Yes to all*
/// and *No to all* (`DoSaveOrNotBox`, NppIO.cpp:1223-1231, read by `fileCloseAll`).
public enum SaveManyDecision: Sendable, Equatable {
	case save
	case discard
	case cancel
	/// *Yes to all*: every later dirty buffer is saved without asking (`saveToAll`).
	case saveAll
	/// *No to all*: nothing more is asked and nothing more is saved (`noSaveToAll`).
	case discardAll
}

/// What became of a close attempt (VIEW-CLOSE-1). Only `cancelled` aborts a Close All: the view's
/// only clean untitled tab simply stays where it is (`removeBufferFromView`, Notepad_plus.cpp:4968-4977).
public enum CloseResult: Sendable, Equatable {
	case closed
	case stays
	case cancelled
}

/// A workspace command that cannot run: a question for the workspace is still open, or the view it
/// targets is hidden.
public enum WorkspaceError: Error, Equatable, LocalizedError {
	case busy
	case viewHidden

	public var errorDescription: String? {
		switch self {
		case .busy: "Another question about the workspace is still open."
		case .viewHidden: "That view is hidden."
		}
	}
}

/// The interactive answers the workspace's rules need.
///
/// Every rule stays in `Workspace`; the app supplies sheets, and tests supply fixed answers, so no
/// rule depends on the UI. A decision that needs no UI answers the Notepad++ default.
@MainActor
public struct WorkspaceDecisions {
	/// *Save file "<name>"?* Yes / No / Cancel.
	public var saveBeforeClose: (Buffer) async -> SaveDecision
	/// The same question with more than one dirty buffer, where Notepad++ also offers *Yes to all*
	/// and *No to all*; the flag says whether the question is a multi-file one.
	public var saveBeforeCloseMany: (Buffer, Bool) async -> SaveManyDecision
	/// The save the answer agreed to; false when it was cancelled or failed (an untitled buffer
	/// goes through Save As here).
	public var save: (Buffer) async throws -> Bool
	/// *"<path>" This file has been modified by another program. Do you want to reload it?* — with
	/// **No** as the default answer for a dirty buffer.
	public var reloadModified: (Buffer) async -> Bool
	/// *The file "<path>" doesn't exist anymore. Keep this file in editor?*
	public var keepDeletedFile: (Buffer) async -> Bool
	/// *"<path>" doesn't exist. Create it?*
	public var createMissingFile: (URL) async -> Bool
	public var reportError: (Error) -> Void

	public init(
		saveBeforeClose: @escaping (Buffer) async -> SaveDecision,
		saveBeforeCloseMany: @escaping (Buffer, Bool) async -> SaveManyDecision,
		save: @escaping (Buffer) async throws -> Bool,
		reloadModified: @escaping (Buffer) async -> Bool,
		keepDeletedFile: @escaping (Buffer) async -> Bool,
		createMissingFile: @escaping (URL) async -> Bool,
		reportError: @escaping (Error) -> Void
	) {
		self.saveBeforeClose = saveBeforeClose
		self.saveBeforeCloseMany = saveBeforeCloseMany
		self.save = save
		self.reloadModified = reloadModified
		self.keepDeletedFile = keepDeletedFile
		self.createMissingFile = createMissingFile
		self.reportError = reportError
	}

	/// Every question answered with Notepad++'s default and errors ignored: for code that never
	/// reaches a prompt (tests of the tab rules, and the initial window build).
	public static var declining: WorkspaceDecisions {
		WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true },
			reloadModified: { _ in false },
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { _ in })
	}
}

/// The moments the session layer has to act on (VIEW-SNAP-1, VIEW-CLOSE-1 step 3).
///
/// The tab rules stay here; the files belong to `SessionController`, so a test can drive the
/// workspace without a settings folder and the controller can be replaced.
@MainActor
public struct SessionHooks {
	/// A buffer is about to stop being the one on screen: snapshot it first
	/// (Notepad_plus.cpp:5265-5270, 5065-5069).
	public var willDeactivate: (Buffer) -> Void
	/// A tab was removed, after the removal committed: `isLastReference` says the buffer left both
	/// views, which is when its snapshot payload goes (NppIO.cpp:1178-1183). The session's membership
	/// is published on every close, not only the last one.
	public var didClose: (Buffer, Bool) -> Void

	public init(
		willDeactivate: @escaping (Buffer) -> Void,
		didClose: @escaping (Buffer, Bool) -> Void
	) {
		self.willDeactivate = willDeactivate
		self.didClose = didClose
	}
}

/// One view's tabs: the ordered tab list, the active tab, and the view's own MRU order.
///
/// The list is the view's, not the buffer's: the same buffer can be in both views, and each view
/// remembers its own caret, scroll position and folds through `BufferStore`.
public struct ViewTabs: Equatable, Sendable {
	public private(set) var buffers: [Buffer.ID] = []
	public private(set) var activeIndex = 0
	/// Most recently used first. `_styleMRU` is on by default (Parameters.h:782).
	public private(set) var mru: [Buffer.ID] = []

	public init() {}

	public var activeID: Buffer.ID? {
		buffers.indices.contains(activeIndex) ? buffers[activeIndex] : nil
	}

	public var isEmpty: Bool { buffers.isEmpty }

	public func contains(_ id: Buffer.ID) -> Bool { buffers.contains(id) }

	public func index(of id: Buffer.ID) -> Int? { buffers.firstIndex(of: id) }

	mutating func append(_ id: Buffer.ID) {
		buffers.append(id)
	}

	/// Makes the tab at `index` the active one and the most recently used.
	mutating func select(_ index: Int) {
		guard buffers.indices.contains(index) else { return }
		activeIndex = index
		touch(buffers[index])
	}

	/// A tab taking another's place at `index` (`DocTabView::setBuffer`).
	mutating func replace(at index: Int, with id: Buffer.ID) {
		guard buffers.indices.contains(index) else { return }
		let outgoing = buffers[index]
		buffers[index] = id
		mru.removeAll { $0 == outgoing }
		if activeIndex == index {
			select(index)
		}
	}

	/// Removes a tab. `nextActive` is the tab to activate afterwards, or nil while another tab stays
	/// active (closing a background tab).
	mutating func remove(at index: Int, nextActive: Int?) {
		guard buffers.indices.contains(index) else { return }
		let outgoing = buffers[index]
		buffers.remove(at: index)
		mru.removeAll { $0 == outgoing }
		if let nextActive {
			select(min(max(nextActive, 0), buffers.count - 1))
		} else if activeIndex > index {
			activeIndex -= 1
		}
	}

	/// Drag-to-reorder: moves `id` to `destination`, keeping the active tab active.
	mutating func move(_ id: Buffer.ID, to destination: Int) {
		guard let current = index(of: id) else { return }
		let active = activeID
		buffers.remove(at: current)
		buffers.insert(id, at: min(max(destination, 0), buffers.count))
		if let active, let position = index(of: active) {
			activeIndex = position
		}
	}

	private mutating func touch(_ id: Buffer.ID) {
		mru.removeAll { $0 == id }
		mru.insert(id, at: 0)
	}
}

/// Notepad++'s workspace: one window, two views, tabs in each, buffers shared between them
/// (VIEW-WIN-1, VIEW-TAB-1, VIEW-MOVE-1, VIEW-OPEN-1, VIEW-CLOSE-1, VIEW-EXT-1).
///
/// The tab rules are plain methods on this model; the panes are the two Scintilla views they drive.
/// Nothing here is SwiftUI, so every rule is tested without a window.
///
/// Every path that can ask something takes the prompt gate (`withPromptGate`, or `beginPromptGate`
/// for the quit): while a question, a panel or the quit is open, no other workspace command runs, so
/// the tab a question is about cannot disappear under it. Every rule still re-checks the store after
/// an answer, because a close that was already in flight can have released the buffer
/// (`closeWithoutAsking`).
@MainActor
public final class Workspace {
	public let store: BufferStore
	public let mainPane: EditorPane
	public let subPane: EditorPane

	public private(set) var main = ViewTabs()
	public private(set) var sub = ViewTabs()
	public private(set) var activeView: EditorViewID = .main
	/// Each view hides on its own rule: the sub view until a document is moved or cloned into it
	/// (VIEW-TAB-1), the main view when it is left with a single clean untitled tab and the other
	/// view is visible (`canHideView`, Notepad_plus.cpp:4898-4908).
	public private(set) var isMainViewVisible = true
	public private(set) var isSubViewVisible = false

	public var autoDetection: AutoDetection = .default
	/// `_styleMRU`: closing a tab activates the most recently used one, and ⌃Tab walks that order.
	public var usesMRU = true
	public var decisions: WorkspaceDecisions

	/// Called whenever the tabs, the active view or a buffer changed, so the window can redraw.
	public var onChange: (() -> Void)?

	/// Called when the last prompt-scoped operation returns, so work that had to wait for the gate can
	/// run now: the app drains the external opens that arrived while a question was up.
	public var onPromptGateClosed: (() -> Void)?

	/// The session layer's moments; nil when nothing remembers the session (a test that does not
	/// care, or the app before its controller exists).
	public var sessionHooks: SessionHooks?

	/// True while a question, a panel or the quit owns this workspace.
	///
	/// Notepad++'s prompts are modal: nothing else runs until they are answered. This is the one gate
	/// that keeps that true here, for every path that can ask something — a close question, a reload or
	/// encoding question, an open or save panel, and the quit.
	public var isAsking: Bool { promptDepth > 0 }

	/// How many prompt-scoped operations are open. A counter, not a flag, because answering a question
	/// can save, and a save can ask again (a Save As panel, then the reload question): the workspace
	/// stays owned until the outermost operation returns.
	private var promptDepth = 0

	/// The current walk down the MRU order, so repeated ⌃Tab keeps going instead of toggling.
	private var mruWalk: (view: EditorViewID, order: [Buffer.ID], position: Int)?

	/// `modelsDirectory` holds Notepad++'s three model files (`LanguageStyles`); the app passes its
	/// bundle's resources, tests the repository's `Sources/NppCore/upstream/models`.
	public init?(decisions: WorkspaceDecisions = .declining, modelsDirectory: URL) {
		guard let store = BufferStore(modelsDirectory: modelsDirectory) else { return nil }
		guard let mainPane = EditorPane(view: .main, store: store),
			let subPane = EditorPane(view: .sub, store: store)
		else {
			return nil
		}
		guard let first = try? store.newUntitledBuffer() else { return nil }

		self.store = store
		self.mainPane = mainPane
		self.subPane = subPane
		self.decisions = decisions

		var tabs = ViewTabs()
		tabs.append(first.id)
		tabs.select(0)
		main = tabs
		store.addReference(first, in: .main)
		mainPane.show(first)
		store.onChange = { [weak self] in self?.onChange?() }
		// The untitled numbering skips the buffers only a hidden view holds (Buffer.cpp:1755-1757).
		store.isViewVisible = { [weak self] view in self?.isVisible(view) ?? true }
		// Typing works before the first click: the main view owns the keyboard from the start.
		focusActivePane()
	}

	/// The window's appearance: light or dark styles in every view (STYLE-APPEAR-1).
	public var appearance: Appearance {
		get { store.appearance }
		set { store.appearance = newValue }
	}

	// MARK: - Queries

	public func pane(_ view: EditorViewID) -> EditorPane {
		view == .main ? mainPane : subPane
	}

	public func tabs(_ view: EditorViewID) -> ViewTabs {
		view == .main ? main : sub
	}

	public func isVisible(_ view: EditorViewID) -> Bool {
		view == .main ? isMainViewVisible : isSubViewVisible
	}

	public func activeBuffer(_ view: EditorViewID) -> Buffer? {
		guard let id = tabs(view).activeID else { return nil }
		return store.buffer(id: id)
	}

	public var activeBuffer: Buffer? { activeBuffer(activeView) }

	/// The view holding a tab for `id`, other than `excluding` when one is given.
	public func view(holding id: Buffer.ID, excluding excluded: EditorViewID? = nil) -> EditorViewID? {
		for view in EditorViewID.allCases where view != excluded {
			if tabs(view).contains(id) { return view }
		}
		return nil
	}

	/// Every open buffer id, in tab order, each once: main first, then sub.
	public func openBufferIDs() -> [Buffer.ID] {
		var ids: [Buffer.ID] = []
		for view in EditorViewID.allCases {
			for id in tabs(view).buffers where !ids.contains(id) {
				ids.append(id)
			}
		}
		return ids
	}

	// MARK: - Activation (VIEW-TAB-1)

	/// Switching the focused view (`switchEditViewTo`). The tab activation check follows on the next
	/// `checkExternalChanges()`.
	public func activate(view: EditorViewID) {
		guard !isAsking, isVisible(view) else { return }
		if view != activeView, let outgoing = activeBuffer {
			sessionHooks?.willDeactivate(outgoing)
		}
		activeView = view
		if let id = tabs(view).activeID, let buffer = store.buffer(id: id) {
			pane(view).show(buffer)
		}
		focusActivePane()
		onChange?()
	}

	/// Activating a tab (`Notepad_plus::activateBuffer`, Notepad_plus.cpp:5262): make it active, show
	/// its document, then check the file on disk (VIEW-EXT-1, Notepad_plus.cpp:7080-7088).
	public func activate(_ id: Buffer.ID, in view: EditorViewID) async {
		guard !isAsking else { return }
		mruWalk = nil
		await activateNow(id, in: view)
	}

	private func activateNow(_ id: Buffer.ID, in view: EditorViewID) async {
		guard isVisible(view) else { return }
		var tabs = tabs(view)
		guard let index = tabs.index(of: id) else { return }
		// In snapshot mode the outgoing buffer is snapshotted before the switch
		// (Notepad_plus.cpp:5265-5270). A switch to the tab already showing is not a switch.
		if let outgoing = pane(view).buffer, outgoing.id != id {
			sessionHooks?.willDeactivate(outgoing)
		}
		tabs.select(index)
		setTabs(tabs, in: view)
		activeView = view
		if let buffer = store.buffer(id: id) {
			pane(view).show(buffer)
		}
		focusActivePane()
		onChange?()
		if let buffer = store.buffer(id: id) {
			await checkExternalChanges(of: buffer)
		}
	}

	/// ⌃Tab: the next tab, in MRU order when the setting is on, in tab order when it is off.
	public func activateNextTab() async {
		guard !isAsking else { return }
		await walkTabs(forward: true)
	}

	/// ⌃⇧Tab: the same walk in the other direction.
	public func activatePreviousTab() async {
		guard !isAsking else { return }
		await walkTabs(forward: false)
	}

	/// Control released: the walk ends, so the next ⌃Tab starts from the active tab again
	/// (`TaskList::TaskListSelectProc`'s WM_KEYUP for VK_CONTROL, TaskList.cpp:239-243).
	public func endMRUWalk() {
		mruWalk = nil
	}

	private func walkTabs(forward: Bool) async {
		let view = activeView
		let tabs = tabs(view)
		guard tabs.buffers.count > 1, let current = tabs.activeID else { return }

		var walk = mruWalk
		if walk == nil || walk?.view != view || walk?.order.contains(current) != true {
			// MRU order starts at its most recently used entry; with MRU off the walk starts at the
			// active tab's index, so Next and Previous move from where the caret is.
			walk = (view, usesMRU ? tabs.mru : tabs.buffers, usesMRU ? 0 : tabs.activeIndex)
		}
		guard let walk else { return }
		let count = walk.order.count
		guard count > 1 else { return }
		let position = ((walk.position + (forward ? 1 : -1)) % count + count) % count
		mruWalk = (walk.view, walk.order, position)
		let target = walk.order[position]
		await activateNow(target, in: view)
	}

	// MARK: - New and Open (VIEW-OPEN-1)

	/// File > New: a new untitled buffer appended to the active view. Notepad++ keeps a clean
	/// untitled tab instead of replacing it — "we want multiple new files if possible"
	/// (`loadBufferIntoView(id, currentView(), true)`, NppIO.cpp:2416-2424).
	@discardableResult
	public func newDocument() async throws -> Buffer {
		try await newDocument(in: activeView)
	}

	/// A new untitled buffer appended to `view`, which becomes the active view: the tab bar's "+" and
	/// a double-click on its empty part (`IDM_FILE_NEW` from the bar, TabBar.cpp:1215-1243).
	@discardableResult
	public func newDocument(in view: EditorViewID) async throws -> Buffer {
		guard !isAsking else { throw WorkspaceError.busy }
		guard isVisible(view) else { throw WorkspaceError.viewHidden }
		let buffer = try store.newUntitledBuffer()
		var tabs = tabs(view)
		tabs.append(buffer.id)
		setTabs(tabs, in: view)
		store.addReference(buffer, in: view)
		await activateNow(buffer.id, in: view)
		return buffer
	}

	/// What became of a request to open a path from outside the app.
	public enum OpenOutcome {
		/// The file is open — or was already, in which case its tab is now active (VIEW-OPEN-1 step 1).
		case opened(Buffer)
		/// The request has not run: a question, a panel or the quit owns the workspace. The caller keeps
		/// the path and asks again when the gate closes; this is never a refusal of the file.
		case busy
		/// The request ran and reported its own error (a missing folder, an unreadable file, a
		/// cancelled *Create it?*), so there is nothing left to retry.
		case failed
	}

	/// Opens a path that arrived from outside the app — the Dock, the Finder, `open -a`, the command
	/// line — while the workspace may be owned by a question. Unlike `open`, a busy workspace says so,
	/// so the caller can keep the path instead of losing the file (VIEW-OPEN-1's last input).
	public func openUnlessPrompting(url: URL, options: NPCLoadOptions? = nil) async -> OpenOutcome {
		guard !isAsking else { return .busy }
		guard let buffer = await open(url: url, options: options) else { return .failed }
		return .opened(buffer)
	}

	/// Opening a file, from any source (File > Open, the Dock, Finder, `open -a`, the command line):
	/// VIEW-OPEN-1.
	@discardableResult
	public func open(url: URL, options: NPCLoadOptions? = nil) async -> Buffer? {
		guard !isAsking else { return nil }
		let standardized = url.standardizedFileURL

		// Step 1: a path already open returns that buffer, which is activated in the view that holds
		// it; it is never cloned into the other view (`switchToFile`, Notepad_plus.cpp:5993-6015).
		if let existing = store.buffer(forURL: standardized) {
			await switchToFile(existing.id)
			return existing
		}

		// Step 2: a missing file in an existing folder asks before creating it; a missing folder is
		// an error.
		if !store.fileProbe.identity(standardized).exists {
			let folder = standardized.deletingLastPathComponent()
			guard store.fileProbe.isDirectory(folder) else {
				decisions.reportError(
					DocumentOpenError.folderMissing(
						path: standardized.path, folder: folder.path))
				return nil
			}
			guard await withPromptGate({ await decisions.createMissingFile(standardized) }) else {
				return nil
			}
			// Exclusive: a file put at the path while the question was open is opened as it is, never
			// emptied (hardening K7.2, N3).
			do {
				try DocumentIO.createMissingFile(at: standardized)
			} catch {
				decisions.reportError(
					DocumentOpenError.notReadable(
						path: standardized.path, reason: "the file could not be created"))
				return nil
			}
		}

		do {
			let buffer = try store.openBuffer(url: standardized, options: options)
			await loadIntoView(buffer, view: activeView)
			return buffer
		} catch {
			decisions.reportError(error)
			return nil
		}
	}

	/// A file dropped on an editor pane. Scintilla accepts file URLs itself and reports each one as
	/// SCN_URIDROPPED (scintilla/cocoa/ScintillaCocoa.mm:1626-1633), so the paths are opened the way
	/// every other source opens them (VIEW-OPEN-1).
	@discardableResult
	public func openDroppedFiles(from notification: EditorNotification) async -> [Buffer] {
		guard !isAsking else { return [] }
		var opened: [Buffer] = []
		for path in notification.droppedPaths {
			if let buffer = await open(url: URL(fileURLWithPath: path)) {
				opened.append(buffer)
			}
		}
		return opened
	}

	/// `Notepad_plus::switchToFile` (Notepad_plus.cpp:5993-6015): activate the buffer in the view that
	/// holds it, and focus that view. A buffer the current view does not hold is never cloned into
	/// it.
	private func switchToFile(_ id: Buffer.ID) async {
		mruWalk = nil
		if tabs(activeView).contains(id) {
			await activateNow(id, in: activeView)
		} else if let holder = view(holding: id) {
			await activateNow(id, in: holder)
		}
	}

	/// `loadBufferIntoView` (Notepad_plus.cpp:4921-4958) and the activation that follows an open.
	private func loadIntoView(_ buffer: Buffer, view: EditorViewID) async {
		mruWalk = nil
		let replaced = addTab(for: buffer, in: view)
		await activateNow(buffer.id, in: view)
		if let replaced {
			store.removeReference(replaced, from: view)
		}
	}

	/// Adds a tab for `buffer` to `view`, or lets it take the place of the view's single clean
	/// untitled tab (VIEW-OPEN-1 step 3, Notepad_plus.cpp:4931-4952) — the same rule serves an open,
	/// a move and a clone (`docGotoAnotherEditView` calls `loadBufferIntoView`, Notepad_plus.cpp:5213).
	///
	/// Returns the replaced buffer, whose reference the caller drops once the pane shows the new
	/// document, so the closed buffer's per-view state is stored while it is still shown.
	@discardableResult
	private func addTab(for buffer: Buffer, in view: EditorViewID) -> Buffer? {
		var tabs = tabs(view)
		guard !tabs.contains(buffer.id) else { return nil }
		var replaced: Buffer?
		if tabs.buffers.count == 1, let onlyID = tabs.activeID, onlyID != buffer.id,
			let only = store.buffer(id: onlyID), only.canBeReplacedByOpen
		{
			replaced = only
			tabs.replace(at: 0, with: buffer.id)
		} else {
			tabs.append(buffer.id)
		}
		setTabs(tabs, in: view)
		store.addReference(buffer, in: view)
		return replaced
	}

	// MARK: - Move and clone (VIEW-MOVE-1)

	/// View > Move to Other View: the active tab moves to the other view.
	public func moveActiveToOtherView() async {
		guard let id = tabs(activeView).activeID else { return }
		await moveOrClone(id, from: activeView, clone: false)
	}

	/// View > Clone to Other View: the same buffer in both views, sharing text and undo.
	public func cloneActiveToOtherView() async {
		guard let id = tabs(activeView).activeID else { return }
		await moveOrClone(id, from: activeView, clone: true)
	}

	/// `Notepad_plus::docGotoAnotherEditView` (Notepad_plus.cpp:5178-5260).
	public func moveOrClone(_ id: Buffer.ID, from source: EditorViewID, clone: Bool) async {
		guard !isAsking else { return }
		let destination = source.other
		guard let buffer = store.buffer(id: id), tabs(source).contains(id) else { return }

		// Step 1: moving the only tab of a view into a hidden view does nothing.
		if !clone, tabs(source).buffers.count == 1, !isVisible(destination) {
			return
		}

		// Step 2's position copy: the destination takes the caret and scroll the source shows.
		if pane(source).buffer === buffer {
			store.setViewState(pane(source).editor.readViewState(), for: buffer, in: source)
		}

		// Step 2: add the tab — taking a single clean untitled tab's place — then copy the position.
		let wasPresent = tabs(destination).contains(id)
		let replaced = wasPresent ? nil : addTab(for: buffer, in: destination)
		if !wasPresent {
			store.copyViewState(of: buffer, from: source, to: destination)
		}

		// Step 3: show the other view if it was hidden.
		showView(destination)

		// Step 2's activation, then step 5's focus on the destination.
		mruWalk = nil
		await activateNow(id, in: destination)
		if let replaced {
			store.removeReference(replaced, from: destination)
		}

		// Step 4: move closes the buffer in the source view. The destination holds a reference, so
		// the close is a clone close and never prompts.
		if !clone {
			closeInView(id, in: source)
		}
		onChange?()
	}

	/// Drag-to-reorder inside one tab bar.
	public func moveTab(_ id: Buffer.ID, in view: EditorViewID, to index: Int) {
		guard !isAsking else { return }
		var tabs = tabs(view)
		tabs.move(id, to: index)
		setTabs(tabs, in: view)
		onChange?()
	}

	// MARK: - Closing (VIEW-CLOSE-1)

	/// `Notepad_plus::fileClose` (NppIO.cpp:1139-1185) for one buffer in one view.
	@discardableResult
	public func close(_ id: Buffer.ID, in view: EditorViewID) async -> CloseResult {
		guard !isAsking else { return .cancelled }
		return await withPromptGate {
			guard tabs(view).contains(id), let buffer = store.buffer(id: id) else {
				return .cancelled
			}

			// Step 1: no prompt for an untitled empty buffer, or for a buffer the other view still
			// shows.
			if needsPrompt(buffer, in: view) {
				let answer = await decisions.saveBeforeClose(buffer)
				guard store.isOpen(buffer) else { return .cancelled }
				switch answer {
				case .cancel:
					return .cancelled
				case .discard:
					break
				case .save:
					guard await saveForClosing(buffer) else { return .cancelled }
				}
			}

			guard store.isOpen(buffer) else { return .cancelled }
			return closeInView(id, in: view)
		}
	}

	/// Closes the active tab of the active view.
	@discardableResult
	public func closeActive() async -> CloseResult {
		guard let id = tabs(activeView).activeID else { return .closed }
		return await close(id, in: activeView)
	}

	/// File > Close All: every buffer of both views (`fileCloseAll`, NppIO.cpp:1204-1400). The
	/// questions come first and the closing second, so a *Cancel* leaves every tab open; the tabs of
	/// the inactive view go first, leaving the active view standing (NppIO.cpp:1380-1395).
	@discardableResult
	public func closeAll() async -> Bool {
		guard !isAsking else { return false }
		return await withPromptGate {
			let targets = allTabs()
			guard await askAboutClosing(targets) else { return false }
			closeTabs(targets)
			return true
		}
	}

	/// File > Close All But Current: everything but the active tab of the active view.
	@discardableResult
	public func closeAllButCurrent() async -> Bool {
		guard let id = tabs(activeView).activeID else { return true }
		return await closeAllBut(id, in: activeView)
	}

	/// Context menu > Close All But This: every tab but the one clicked. A clone of it in the other
	/// view goes too — the buffer stays open, so nothing is lost (`fileCloseAllButCurrent` closes
	/// every tab of the non-current view, NppIO.cpp:1723-1741).
	@discardableResult
	public func closeAllBut(_ id: Buffer.ID, in view: EditorViewID) async -> Bool {
		guard !isAsking else { return false }
		return await withPromptGate {
			let targets = allTabs().filter { !($0.id == id && $0.view == view) }
			guard await askAboutClosing(targets) else { return false }
			closeTabs(targets)
			return true
		}
	}

	/// Context menu > Close All to the Left / Right of a tab (`IDM_FILE_CLOSEALL_TOLEFT`/`TORIGHT`).
	@discardableResult
	public func closeAll(in view: EditorViewID, onSide side: TabSide, of id: Buffer.ID) async -> Bool {
		guard !isAsking else { return false }
		return await withPromptGate {
			guard let anchor = tabs(view).index(of: id) else { return true }
			let indices: [Int]
			switch side {
			case .left: indices = Array(0..<anchor)
			case .right: indices = Array((anchor + 1)..<tabs(view).buffers.count)
			}
			let targets = indices.compactMap { index -> (id: Buffer.ID, view: EditorViewID)? in
				guard tabs(view).buffers.indices.contains(index) else { return nil }
				return (id: tabs(view).buffers[index], view: view)
			}
			guard await askAboutClosing(targets) else { return false }
			closeTabs(targets)
			return true
		}
	}

	public enum TabSide: Sendable, Equatable {
		case left
		case right
	}

	/// Every tab of both views, main first, in tab order.
	private func allTabs() -> [(id: Buffer.ID, view: EditorViewID)] {
		EditorViewID.allCases.flatMap { view in
			tabs(view).buffers.map { (id: $0, view: view) }
		}
	}

	/// The first pass of the Close All family: ask about every dirty buffer that is about to close,
	/// once per buffer, honouring *Yes to all* and *No to all* (`fileCloseAll`, NppIO.cpp:1204-1378).
	/// False means one answer was *Cancel*, and then nothing is closed.
	///
	/// The caller holds the prompt gate for both passes, so the workspace stays owned from the first
	/// question to the last close.
	private func askAboutClosing(_ targets: [(id: Buffer.ID, view: EditorViewID)]) async -> Bool {
		// Which views these targets close. A buffer that keeps a reference afterwards is a clone
		// close, which never asks (VIEW-CLOSE-1 step 1), so only the closing of its final retained
		// reference may prompt.
		var closedViews: [Buffer.ID: Set<EditorViewID>] = [:]
		for target in targets {
			closedViews[target.id, default: []].insert(target.view)
		}

		var seen: Set<Buffer.ID> = []
		var pending: [Buffer] = []
		for target in targets {
			guard let buffer = store.buffer(id: target.id), !seen.contains(buffer.id) else {
				continue
			}
			seen.insert(buffer.id)
			let retainedAfterwards = store.references(of: buffer)
				.subtracting(closedViews[buffer.id] ?? [])
			if !retainedAfterwards.isEmpty {
				continue
			}
			// An untitled buffer with no text has nothing to lose (NppIO.cpp:1223-1226).
			if buffer.isDirty, !(buffer.isUntitled && buffer.isEmpty) {
				pending.append(buffer)
			}
		}

		let isMulti = pending.count > 1
		var saveAll = false
		for buffer in pending {
			if saveAll {
				guard await saveForClosing(buffer) else { return false }
				continue
			}
			let answer = await withPromptGate { await decisions.saveBeforeCloseMany(buffer, isMulti) }
			guard store.isOpen(buffer) else { return false }
			switch answer {
			case .cancel:
				return false
			case .discard:
				continue
			case .save:
				guard await saveForClosing(buffer) else { return false }
			case .saveAll:
				guard await saveForClosing(buffer) else { return false }
				saveAll = true
			case .discardAll:
				return true
			}
		}
		return true
	}

	/// The second pass of the Close All family: close what was asked about, the inactive view first
	/// and each view from right to left, so the active view is the one left standing.
	private func closeTabs(_ targets: [(id: Buffer.ID, view: EditorViewID)]) {
		let views = EditorViewID.allCases.sorted { lhs, rhs in
			(lhs == activeView ? 1 : 0) < (rhs == activeView ? 1 : 0)
		}
		for view in views {
			for target in targets.reversed() where target.view == view {
				guard tabs(view).contains(target.id) else { continue }
				closeInView(target.id, in: view)
			}
		}
	}

	/// Saves a buffer the user agreed to save, reporting a failure instead of throwing it at the
	/// close path. False means the close must abort (VIEW-CLOSE-1 step 2). The caller holds the
	/// prompt gate, so the save's own Save As panel and questions stay inside the close's ownership.
	private func saveForClosing(_ buffer: Buffer) async -> Bool {
		do {
			let saved = try await decisions.save(buffer)
			guard store.isOpen(buffer) else { return false }
			return saved
		} catch {
			decisions.reportError(error)
			return false
		}
	}

	/// Whether closing `buffer` in `view` asks anything: a clone (the other view still holds it) and
	/// an untitled empty buffer never do (VIEW-CLOSE-1 step 1).
	private func needsPrompt(_ buffer: Buffer, in view: EditorViewID) -> Bool {
		let isClone = self.view(holding: buffer.id, excluding: view) != nil
		let isUntitledAndEmpty = buffer.isUntitled && buffer.isEmpty
		return !isClone && !isUntitledAndEmpty && buffer.isDirty
	}

	/// Closes a tab without asking: what a close that is already in flight does while a question for
	/// this workspace is open, and what VIEW-EXT-1's deleted-file *No* uses.
	@discardableResult
	func closeWithoutAsking(_ id: Buffer.ID, in view: EditorViewID) -> CloseResult {
		closeInView(id, in: view)
	}

	/// `Notepad_plus::doClose` (NppIO.cpp:852-966) and `removeBufferFromView`
	/// (Notepad_plus.cpp:4960-5035). `stays` means the view's only clean untitled tab, which is not a
	/// cancel: Close All carries on with the other tabs.
	@discardableResult
	private func closeInView(_ id: Buffer.ID, in view: EditorViewID) -> CloseResult {
		let countBefore = tabs(view).buffers.count
		let closedTheActiveTab = view == activeView && tabs(view).activeID == id
		let result = removeFromView(id, in: view)
		// Step 7: a view left with one clean untitled tab goes away when the other view is visible.
		if countBefore == 1, canHideView(view) {
			hideView(view)
		}
		// Keyboard focus follows the tab the close activated, and the view that survives when the
		// closed view leaves the window; closing a background tab changes neither.
		if closedTheActiveTab {
			focusActivePane()
		}
		return result
	}

	@discardableResult
	private func removeFromView(_ id: Buffer.ID, in view: EditorViewID) -> CloseResult {
		var tabs = tabs(view)
		guard let index = tabs.index(of: id), let buffer = store.buffer(id: id) else { return .cancelled }

		// Step 4: the view's only tab stays while it is a clean untitled "new N".
		if tabs.buffers.count == 1, buffer.isUntitled, !buffer.isDirty {
			return .stays
		}

		let wasActive = tabs.activeIndex == index
		let isLastReference = store.references(of: buffer).subtracting([view]).isEmpty
		if tabs.buffers.count == 1 {
			// Step 6: a fresh "new N" takes the only tab's place.
			guard let fresh = try? store.newUntitledBuffer() else { return .cancelled }
			tabs.replace(at: index, with: fresh.id)
			setTabs(tabs, in: view)
			store.addReference(fresh, in: view)
			if wasActive {
				pane(view).show(fresh)
			}
			store.removeReference(buffer, from: view)
			// The close happened: only now is it reported, so a close that could not finish keeps the
			// buffer, its payload and its session entry (VIEW-CLOSE-1 step 3).
			sessionHooks?.didClose(buffer, isLastReference)
			onChange?()
			return .closed
		}

		// Step 5 decides which tab is activated; a background tab changes nothing.
		let next = wasActive ? nextActiveIndex(closing: index, in: tabs) : nil
		tabs.remove(at: index, nextActive: next)
		setTabs(tabs, in: view)
		if wasActive, let activeID = tabs.activeID, let active = store.buffer(id: activeID) {
			pane(view).show(active)
		}
		store.removeReference(buffer, from: view)
		sessionHooks?.didClose(buffer, isLastReference)
		onChange?()
		return .closed
	}

	/// Step 5: by default the most recently used other tab of the view (`_styleMRU`, from the task
	/// list); with MRU off, the tab now at the same index, or the previous one when the closed tab
	/// was last.
	private func nextActiveIndex(closing index: Int, in tabs: ViewTabs) -> Int? {
		let closed = tabs.buffers[index]
		if usesMRU {
			for id in tabs.mru where id != closed {
				if let position = tabs.buffers.firstIndex(of: id) {
					return position > index ? position - 1 : position
				}
			}
		}
		return index == tabs.buffers.count - 1 ? index - 1 : index
	}

	/// `canHideView` (Notepad_plus.cpp:4898-4908): the view is visible, the other view is visible
	/// too, and the view holds one clean untitled tab. Either view can go, as in Notepad++.
	private func canHideView(_ view: EditorViewID) -> Bool {
		guard isVisible(view), isVisible(view.other) else { return false }
		let tabs = tabs(view)
		guard tabs.buffers.count == 1, let only = tabs.activeID,
			let buffer = store.buffer(id: only)
		else {
			return false
		}
		return buffer.isUntitled && !buffer.isDirty
	}

	/// `showView`: a hidden view becomes visible again.
	private func showView(_ view: EditorViewID) {
		if view == .main {
			isMainViewVisible = true
		} else {
			isSubViewVisible = true
		}
	}

	/// `hideView`: the view folds away and the other one takes the focus.
	private func hideView(_ view: EditorViewID) {
		guard isVisible(view), isVisible(view.other) else { return }
		if view == .main {
			isMainViewVisible = false
		} else {
			isSubViewVisible = false
		}
		if activeView == view {
			activeView = view.other
		}
		onChange?()
	}

	/// VIEW-EXT-1's deleted-file *No*: close the buffer in both views without a save prompt, the
	/// current view last so the window keeps a view to focus.
	private func closeWithoutSaving(_ id: Buffer.ID) {
		for view in [activeView.other, activeView] where tabs(view).contains(id) {
			closeWithoutAsking(id, in: view)
		}
	}

	// MARK: - Saving

	/// Saves the active buffer (Save / Save As, chosen by the decision provider).
	@discardableResult
	public func saveActive() async -> Bool {
		guard !isAsking else { return false }
		guard let buffer = activeBuffer else { return true }
		return await withPromptGate {
			do {
				let saved = try await decisions.save(buffer)
				onChange?()
				return saved
			} catch {
				decisions.reportError(error)
				return false
			}
		}
	}

	/// File > Save All: every modified buffer (`IDM_FILE_SAVEALL`).
	@discardableResult
	public func saveAll() async -> Bool {
		guard !isAsking else { return false }
		return await withPromptGate {
			for buffer in store.buffers where buffer.isDirty {
				do {
					guard try await decisions.save(buffer) else { return false }
				} catch {
					decisions.reportError(error)
					return false
				}
			}
			onChange?()
			return true
		}
	}

	/// Save As' path check (`fileSaveAs`, NppIO.cpp:2048-2087): a path another buffer already holds is
	/// refused with Notepad++'s message, and its holder is activated instead. Saving a buffer over its
	/// own path stays legitimate.
	///
	/// Not gated by `isAsking`: the save a close question agreed to runs it.
	public func canSave(_ buffer: Buffer, to url: URL) async -> Bool {
		let standardized = url.standardizedFileURL
		guard let holder = store.buffer(forURL: standardized), holder !== buffer else { return true }
		decisions.reportError(DocumentOpenError.alreadyOpen(path: standardized.path))
		await switchToFile(holder.id)
		return false
	}

	// MARK: - External change (VIEW-EXT-1)

	/// Checks the files the Auto-detection setting covers: run on app activation and on tab
	/// activation.
	public func checkExternalChanges() async {
		guard !isAsking, autoDetection.isEnabled else { return }
		// The whole scan is one prompt-scoped operation: the reload question of one buffer holds the
		// workspace until the next check of the same pass, so a command cannot close or open over the
		// buffer whose file changed while the user is being asked about it.
		await withPromptGate {
			for id in externalCheckScope() {
				guard let buffer = store.buffer(id: id) else { continue }
				if buffer.checkFileState() {
					await react(to: buffer)
				}
			}
		}
	}

	/// The check that follows one tab activation.
	public func checkExternalChanges(of buffer: Buffer) async {
		guard !isAsking, autoDetection.isEnabled else { return }
		await withPromptGate {
			guard buffer.checkFileState() else { return }
			await react(to: buffer)
		}
	}

	/// *Current file* is the active buffer of the active view plus the other view's when that view is
	/// visible (`FileManager::checkFilesystemChanges`, Buffer.cpp:850-882); the `…Old` values check
	/// every open file.
	private func externalCheckScope() -> [Buffer.ID] {
		if autoDetection.checksAllBuffers {
			return openBufferIDs()
		}
		var ids: [Buffer.ID] = []
		if let id = tabs(activeView).activeID {
			ids.append(id)
		}
		let other = activeView.other
		if isVisible(other), let id = tabs(other).activeID, !ids.contains(id) {
			ids.append(id)
		}
		return ids
	}

	/// A Save that found its file replaced (`DocumentIOError.fileChangedOnDisk`, or
	/// `.fileChangedOnDiskKeptAside` when it also kept a file aside) asks VIEW-EXT-1's question for the
	/// status the save recorded, as the activation check would.
	///
	/// Not gated by `isAsking`: the save that found the change already holds the gate, and the question
	/// nests inside it.
	public func reactToChangeFoundBySave(_ buffer: Buffer) async {
		await react(to: buffer)
		onChange?()
	}

	/// `Notepad_plus::notifyBufferChanged` (Notepad_plus.cpp:6808-6935).
	private func react(to buffer: Buffer) async {
		switch buffer.fileStatus {
		case .regular:
			return

		case .modified:
			let silentlyReloads = autoDetection.silentlyReloads && !buffer.isDirty
			if !silentlyReloads {
				guard await withPromptGate({ await decisions.reloadModified(buffer) }) else {
					// No: the edits stay and the buffer no longer matches the disk, so it is dirty.
					buffer.markOutOfSyncWithDisk()
					return
				}
				// The answer is worth nothing when the buffer was closed while the question was open.
				guard store.isOpen(buffer) else { return }
			}
			do {
				try buffer.reload(
					options: store.loadOptions, forcedCodePage: buffer.encoding.codePage,
					autodetect: buffer.encoding.codePage == -1)
				if autoDetection.scrollsToEnd {
					for pane in [mainPane, subPane] where pane.buffer === buffer {
						pane.scrollToEnd()
					}
				}
				onChange?()
			} catch {
				decisions.reportError(error)
			}

		case .deleted:
			let keep = await withPromptGate { await decisions.keepDeletedFile(buffer) }
			guard store.isOpen(buffer) else { return }
			guard keep else {
				closeWithoutSaving(buffer.id)
				return
			}
			// Keep: the buffer is already marked dirty by the check (Buffer.cpp:503).
			onChange?()
		}
	}

	// MARK: - Restoring a session (VIEW-LAUNCH-1)

	/// Replaces both tab lists with a restored session's. The caller has created the buffers and
	/// their per-view state; nothing is asked here and no external check runs, so a launch is one
	/// silent step followed by the launch check.
	///
	/// The workspace's own first untitled buffer is released, unless the session restored nothing.
	public func adopt(
		main mainBuffers: [Buffer], mainActiveIndex: Int,
		sub subBuffers: [Buffer], subActiveIndex: Int,
		activeView restoredActiveView: EditorViewID
	) {
		guard !mainBuffers.isEmpty || !subBuffers.isEmpty else { return }

		// What the views hold now, before anything changes. A buffer that survives the restore — one
		// the caller passed in, or a clone of one — keeps its reference, so it is never released.
		let previous: [(buffer: Buffer, view: EditorViewID)] = EditorViewID.allCases.flatMap { view in
			tabs(view).buffers.compactMap { id in
				store.buffer(id: id).map { (buffer: $0, view: view) }
			}
		}

		var mainTabs = ViewTabs()
		for buffer in mainBuffers {
			mainTabs.append(buffer.id)
		}
		mainTabs.select(min(max(mainActiveIndex, 0), max(mainBuffers.count - 1, 0)))
		var subTabs = ViewTabs()
		for buffer in subBuffers {
			subTabs.append(buffer.id)
		}
		subTabs.select(min(max(subActiveIndex, 0), max(subBuffers.count - 1, 0)))
		setTabs(mainTabs, in: .main)
		setTabs(subTabs, in: .sub)

		// New references first, then the obsolete ones go.
		for buffer in mainBuffers {
			store.addReference(buffer, in: .main)
		}
		for buffer in subBuffers {
			store.addReference(buffer, in: .sub)
		}
		// A pane showing a buffer that is leaving is detached before that buffer can be released, so
		// no released document is asked for its view state.
		for view in EditorViewID.allCases {
			guard let shown = pane(view).buffer, !tabs(view).contains(shown.id) else { continue }
			pane(view).detach()
		}
		for entry in previous where !tabs(entry.view).contains(entry.buffer.id) {
			store.removeReference(entry.buffer, from: entry.view)
		}

		isMainViewVisible = true
		isSubViewVisible = !subBuffers.isEmpty
		activeView = isVisible(restoredActiveView) ? restoredActiveView : .main
		for view in EditorViewID.allCases {
			if let id = tabs(view).activeID, let buffer = store.buffer(id: id) {
				pane(view).show(buffer)
			} else {
				pane(view).detach()
			}
		}
		focusActivePane()
		onChange?()
	}

	/// The check that follows a launch in snapshot mode: every restored buffer, not only the current
	/// file of each view, so a file changed since the snapshot asks its question
	/// (VIEW-LAUNCH-1, Notepad_plus_Window.cpp:436-441).
	public func checkExternalChangesForRestoredSession() async {
		guard !isAsking, autoDetection.isEnabled else { return }
		await withPromptGate {
			for id in openBufferIDs() {
				guard let buffer = store.buffer(id: id) else { continue }
				if buffer.checkFileState() {
					await react(to: buffer)
				}
			}
		}
	}

	// MARK: - Questions

	/// Runs one prompt-scoped operation: every question it asks and every panel it opens holds the
	/// workspace until it returns, its own nested questions included. Commands that would change the
	/// tabs, the files or the buffers are refused meanwhile, so the buffer a question is about cannot
	/// be closed, opened over, saved, moved or quit from under it.
	public func withPromptGate<T>(_ operation: () async throws -> T) async rethrows -> T {
		promptDepth += 1
		defer {
			promptDepth -= 1
			if promptDepth == 0 {
				onPromptGateClosed?()
			}
		}
		return try await operation()
	}

	/// Takes the gate synchronously, for a caller that must know before it returns whether it may
	/// start asking: `applicationShouldTerminate` has to own the workspace from the moment it answers
	/// `.terminateLater`, or a command could slip in before the first question.
	///
	/// False when a question, a panel or another quit already owns the workspace; the caller then does
	/// nothing, and must not call `endPromptGate()`.
	public func beginPromptGate() -> Bool {
		guard promptDepth == 0 else { return false }
		promptDepth = 1
		return true
	}

	/// Releases a gate taken by `beginPromptGate()`.
	public func endPromptGate() {
		promptDepth = max(promptDepth - 1, 0)
		if promptDepth == 0 {
			onPromptGateClosed?()
		}
	}

	// MARK: - Keyboard focus

	/// Keyboard focus follows the active view and its active tab: the pane typing edits is the pane the
	/// tab bar, the status bar and Save act on.
	///
	/// Each view has one edit view for its whole life, so a tab switch inside a view keeps the keyboard
	/// where it is, and switching the view grabs it — `switchEditViewTo` calls `_pEditView->grabFocus()`
	/// (Notepad_plus.cpp:5042, 5058), which is `::SetFocus(_hSelf)` on that view
	/// (WinControls/Window.h:97-99). macOS needs one more step Notepad++ does not: a pane whose view
	/// SwiftUI has not attached yet — the sub view revealed by a clone or a move — keeps the claim and
	/// takes the keyboard as soon as it joins the window. A hidden view releases it.
	private func focusActivePane() {
		for view in EditorViewID.allCases {
			pane(view).setKeyboardFocusOwner(view == activeView && isVisible(view))
		}
	}

	// MARK: - Menu state

	/// VIEW-MOVE-1 step 1: the command does nothing for the only tab of a view when the other view
	/// is hidden, so the menu entry is disabled.
	public var canMoveToOtherView: Bool {
		guard tabs(activeView).activeID != nil else { return false }
		return !(tabs(activeView).buffers.count == 1 && !isVisible(activeView.other))
	}
}

// MARK: - Internals

extension Workspace {
	private func setTabs(_ tabs: ViewTabs, in view: EditorViewID) {
		if view == .main {
			main = tabs
		} else {
			sub = tabs
		}
	}
}
