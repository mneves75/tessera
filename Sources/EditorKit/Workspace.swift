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

/// The interactive answers the workspace's rules need.
///
/// Every rule stays in `Workspace`; the app supplies sheets, and tests supply fixed answers, so no
/// rule depends on the UI. A decision that needs no UI answers the Notepad++ default.
@MainActor
public struct WorkspaceDecisions {
	/// *Save file "<name>"?* Yes / No / Cancel.
	public var saveBeforeClose: (Buffer) async -> SaveDecision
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
		save: @escaping (Buffer) async throws -> Bool,
		reloadModified: @escaping (Buffer) async -> Bool,
		keepDeletedFile: @escaping (Buffer) async -> Bool,
		createMissingFile: @escaping (URL) async -> Bool,
		reportError: @escaping (Error) -> Void
	) {
		self.saveBeforeClose = saveBeforeClose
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
			save: { _ in true },
			reloadModified: { _ in false },
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { _ in })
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
@MainActor
public final class Workspace {
	public let store: BufferStore
	public let mainPane: EditorPane
	public let subPane: EditorPane

	public private(set) var main = ViewTabs()
	public private(set) var sub = ViewTabs()
	public private(set) var activeView: EditorViewID = .main
	/// The sub view is hidden until a document is moved or cloned into it (VIEW-TAB-1).
	public private(set) var isSubViewVisible = false

	public var autoDetection: AutoDetection = .default
	/// `_styleMRU`: closing a tab activates the most recently used one, and ⌃Tab walks that order.
	public var usesMRU = true
	public var decisions: WorkspaceDecisions

	/// Called whenever the tabs, the active view or a buffer changed, so the window can redraw.
	public var onChange: (() -> Void)?

	/// The current walk down the MRU order, so repeated ⌃Tab keeps going instead of toggling.
	private var mruWalk: (view: EditorViewID, order: [Buffer.ID], position: Int)?

	public init?(decisions: WorkspaceDecisions = .declining) {
		guard let store = BufferStore() else { return nil }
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
	}

	// MARK: - Queries

	public func pane(_ view: EditorViewID) -> EditorPane {
		view == .main ? mainPane : subPane
	}

	public func tabs(_ view: EditorViewID) -> ViewTabs {
		view == .main ? main : sub
	}

	public func isVisible(_ view: EditorViewID) -> Bool {
		view == .main || isSubViewVisible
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
		guard isVisible(view) else { return }
		activeView = view
		if let id = tabs(view).activeID, let buffer = store.buffer(id: id) {
			pane(view).show(buffer)
		}
		onChange?()
	}

	/// Activating a tab (`Notepad_plus::activateBuffer`, Notepad_plus.cpp:5262): make it active, show
	/// its document, then check the file on disk (VIEW-EXT-1, Notepad_plus.cpp:7080-7088).
	public func activate(_ id: Buffer.ID, in view: EditorViewID) async {
		mruWalk = nil
		await activateNow(id, in: view)
	}

	private func activateNow(_ id: Buffer.ID, in view: EditorViewID) async {
		var tabs = tabs(view)
		guard let index = tabs.index(of: id) else { return }
		tabs.select(index)
		setTabs(tabs, in: view)
		activeView = view
		if let buffer = store.buffer(id: id) {
			pane(view).show(buffer)
		}
		onChange?()
		if let buffer = store.buffer(id: id) {
			await checkExternalChanges(of: buffer)
		}
	}

	/// ⌃Tab: the next tab, in MRU order when the setting is on, in tab order when it is off.
	public func activateNextTab() async {
		await walkTabs(forward: true)
	}

	/// ⌃⇧Tab: the same walk in the other direction.
	public func activatePreviousTab() async {
		await walkTabs(forward: false)
	}

	private func walkTabs(forward: Bool) async {
		let view = activeView
		let tabs = tabs(view)
		guard tabs.buffers.count > 1, let current = tabs.activeID else { return }

		var walk = mruWalk
		if walk == nil || walk?.view != view || walk?.order.contains(current) != true {
			walk = (view, usesMRU ? tabs.mru : tabs.buffers, 0)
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
		let buffer = try store.newUntitledBuffer()
		var tabs = tabs(activeView)
		tabs.append(buffer.id)
		setTabs(tabs, in: activeView)
		store.addReference(buffer, in: activeView)
		await activate(buffer.id, in: activeView)
		return buffer
	}

	/// Opening a file, from any source (File > Open, the Dock, Finder, `open -a`, the command line):
	/// VIEW-OPEN-1.
	@discardableResult
	public func open(url: URL, options: NPCLoadOptions? = nil) async -> Buffer? {
		let standardized = url.standardizedFileURL
		let target = activeView

		// Step 1: a path already open returns that buffer, which is activated; no second buffer.
		if let existing = store.buffer(forURL: standardized) {
			await loadIntoView(existing, view: target)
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
			guard await decisions.createMissingFile(standardized) else { return nil }
			guard FileManager.default.createFile(atPath: standardized.path, contents: nil) else {
				decisions.reportError(
					DocumentOpenError.notReadable(
						path: standardized.path, reason: "the file could not be created"))
				return nil
			}
		}

		do {
			let buffer = try store.openBuffer(url: standardized, options: options)
			await loadIntoView(buffer, view: target)
			return buffer
		} catch {
			decisions.reportError(error)
			return nil
		}
	}

	/// `loadBufferIntoView` (Notepad_plus.cpp:4921-4958) and the activation that follows an open.
	private func loadIntoView(_ buffer: Buffer, view: EditorViewID) async {
		var tabs = tabs(view)
		var replaced: Buffer?

		if !tabs.contains(buffer.id) {
			// Step 3: the opened buffer takes the view's single clean untitled tab, and that untitled
			// buffer is closed. The pane swaps first, so the closed buffer's document is still shown
			// while its per-view state is stored.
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
		}

		await activate(buffer.id, in: view)
		if let replaced {
			store.removeReference(replaced, from: view)
		}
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

		if !tabs(destination).contains(id) {
			var tabs = tabs(destination)
			tabs.append(id)
			setTabs(tabs, in: destination)
			store.addReference(buffer, in: destination)
			store.copyViewState(of: buffer, from: source, to: destination)
		}

		// Step 3: show the other view if it was hidden.
		if destination == .sub, !isSubViewVisible {
			isSubViewVisible = true
		}

		// Step 2's activation, then step 5's focus on the destination.
		await activate(id, in: destination)

		// Step 4: move closes the buffer in the source view. The destination holds a reference, so
		// the close is a clone close and never prompts.
		if !clone {
			await close(id, in: source)
		}
		onChange?()
	}

	/// Drag-to-reorder inside one tab bar.
	public func moveTab(_ id: Buffer.ID, in view: EditorViewID, to index: Int) {
		var tabs = tabs(view)
		tabs.move(id, to: index)
		setTabs(tabs, in: view)
		onChange?()
	}

	// MARK: - Closing (VIEW-CLOSE-1)

	/// `Notepad_plus::fileClose` (NppIO.cpp:1139-1185) for one buffer in one view.
	@discardableResult
	public func close(_ id: Buffer.ID, in view: EditorViewID) async -> Bool {
		guard tabs(view).contains(id), let buffer = store.buffer(id: id) else { return false }

		// Step 1: no prompt for an untitled empty buffer, or for a buffer the other view still shows.
		let isClone = self.view(holding: id, excluding: view) != nil
		let isUntitledAndEmpty = buffer.isUntitled && buffer.text.isEmpty
		if !isClone, !isUntitledAndEmpty, buffer.isDirty {
			switch await decisions.saveBeforeClose(buffer) {
			case .cancel:
				return false
			case .discard:
				break
			case .save:
				do {
					guard try await decisions.save(buffer) else { return false }
				} catch {
					decisions.reportError(error)
					return false
				}
			}
		}

		return closeInView(id, in: view)
	}

	/// Closes the active tab of the active view.
	@discardableResult
	public func closeActive() async -> Bool {
		guard let id = tabs(activeView).activeID else { return true }
		return await close(id, in: activeView)
	}

	/// File > Close All: every buffer of both views (`fileCloseAll`, NppIO.cpp:1204-1400).
	@discardableResult
	public func closeAll() async -> Bool {
		for id in openBufferIDs() {
			for view in EditorViewID.allCases where tabs(view).contains(id) {
				guard await close(id, in: view) else { return false }
			}
		}
		return true
	}

	/// File > Close All But Current: everything but the active tab of the active view.
	@discardableResult
	public func closeAllButCurrent() async -> Bool {
		guard let current = tabs(activeView).activeID else { return true }
		for id in openBufferIDs() where id != current {
			for view in EditorViewID.allCases where tabs(view).contains(id) {
				guard await close(id, in: view) else { return false }
			}
		}
		return true
	}

	/// Context menu > Close All to the Left / Right of a tab (`IDM_FILE_CLOSEALL_TOLEFT`/`TORIGHT`).
	@discardableResult
	public func closeAll(in view: EditorViewID, onSide side: TabSide, of id: Buffer.ID) async -> Bool {
		guard let anchor = tabs(view).index(of: id) else { return true }
		let indices: [Int]
		switch side {
		case .left: indices = Array(0..<anchor)
		case .right: indices = Array((anchor + 1)..<tabs(view).buffers.count)
		}
		let ids = indices.compactMap { index -> Buffer.ID? in
			guard tabs(view).buffers.indices.contains(index) else { return nil }
			return tabs(view).buffers[index]
		}
		for closed in ids where tabs(view).contains(closed) {
			guard await close(closed, in: view) else { return false }
		}
		return true
	}

	public enum TabSide: Sendable, Equatable {
		case left
		case right
	}

	/// `Notepad_plus::doClose` (NppIO.cpp:852-966) and `removeBufferFromView`
	/// (Notepad_plus.cpp:4960-5035). Returns false when the tab stayed, which only the last-tab rule
	/// of step 4 does.
	@discardableResult
	private func closeInView(_ id: Buffer.ID, in view: EditorViewID) -> Bool {
		let countBefore = tabs(view).buffers.count
		let removed = removeFromView(id, in: view)
		// Step 7: a view left with one clean untitled tab goes away when the other view is visible.
		if countBefore == 1, canHideView(view) {
			hideView(view)
		}
		return removed
	}

	@discardableResult
	private func removeFromView(_ id: Buffer.ID, in view: EditorViewID) -> Bool {
		var tabs = tabs(view)
		guard let index = tabs.index(of: id), let buffer = store.buffer(id: id) else { return false }

		// Step 4: the view's only tab stays while it is a clean untitled "new N".
		if tabs.buffers.count == 1, buffer.isUntitled, !buffer.isDirty {
			return false
		}

		let wasActive = tabs.activeIndex == index
		if tabs.buffers.count == 1 {
			// Step 6: a fresh "new N" takes the only tab's place.
			guard let fresh = try? store.newUntitledBuffer() else { return false }
			tabs.replace(at: index, with: fresh.id)
			setTabs(tabs, in: view)
			store.addReference(fresh, in: view)
			if wasActive {
				pane(view).show(fresh)
			}
			store.removeReference(buffer, from: view)
			onChange?()
			return true
		}

		// Step 5 decides which tab is activated; a background tab changes nothing.
		let next = wasActive ? nextActiveIndex(closing: index, in: tabs) : nil
		tabs.remove(at: index, nextActive: next)
		setTabs(tabs, in: view)
		if wasActive, let activeID = tabs.activeID, let active = store.buffer(id: activeID) {
			pane(view).show(active)
		}
		store.removeReference(buffer, from: view)
		onChange?()
		return true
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

	/// `canHideView` (Notepad_plus.cpp:4895-4904): visible, both views active, one clean untitled
	/// tab. Tessera's window always shows the main view, so only the sub view can go away.
	private func canHideView(_ view: EditorViewID) -> Bool {
		guard view == .sub, isSubViewVisible else { return false }
		let tabs = tabs(view)
		guard tabs.buffers.count == 1, let only = tabs.activeID,
			let buffer = store.buffer(id: only)
		else {
			return false
		}
		return buffer.isUntitled && !buffer.isDirty
	}

	/// `hideView`: the sub view folds away and the main view takes the focus.
	private func hideView(_ view: EditorViewID) {
		guard view == .sub else { return }
		isSubViewVisible = false
		if activeView == view {
			activeView = .main
		}
		onChange?()
	}

	/// VIEW-EXT-1's deleted-file *No*: close the buffer in both views without a save prompt, the
	/// current view last so the window keeps a view to focus.
	private func closeWithoutSaving(_ id: Buffer.ID) {
		for view in [activeView.other, activeView] where tabs(view).contains(id) {
			closeInView(id, in: view)
		}
	}

	// MARK: - Saving

	/// Saves the active buffer (Save / Save As, chosen by the decision provider).
	@discardableResult
	public func saveActive() async -> Bool {
		guard let buffer = activeBuffer else { return true }
		do {
			let saved = try await decisions.save(buffer)
			onChange?()
			return saved
		} catch {
			decisions.reportError(error)
			return false
		}
	}

	/// File > Save All: every modified buffer (`IDM_FILE_SAVEALL`).
	@discardableResult
	public func saveAll() async -> Bool {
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

	// MARK: - External change (VIEW-EXT-1)

	/// Checks the files the Auto-detection setting covers: run on app activation and on tab
	/// activation.
	public func checkExternalChanges() async {
		guard autoDetection.isEnabled else { return }
		for id in externalCheckScope() {
			guard let buffer = store.buffer(id: id) else { continue }
			if buffer.checkFileState() {
				await react(to: buffer)
			}
		}
	}

	/// The check that follows one tab activation.
	public func checkExternalChanges(of buffer: Buffer) async {
		guard autoDetection.isEnabled else { return }
		guard buffer.checkFileState() else { return }
		await react(to: buffer)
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

	/// `Notepad_plus::notifyBufferChanged` (Notepad_plus.cpp:6808-6935).
	private func react(to buffer: Buffer) async {
		switch buffer.fileStatus {
		case .regular:
			return

		case .modified:
			let silentlyReloads = autoDetection.silentlyReloads && !buffer.isDirty
			if !silentlyReloads {
				guard await decisions.reloadModified(buffer) else {
					// No: the edits stay and the buffer no longer matches the disk, so it is dirty.
					buffer.markOutOfSyncWithDisk()
					return
				}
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
			guard await decisions.keepDeletedFile(buffer) else {
				closeWithoutSaving(buffer.id)
				return
			}
			// Keep: the buffer is already marked dirty by the check (Buffer.cpp:503).
			onChange?()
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
