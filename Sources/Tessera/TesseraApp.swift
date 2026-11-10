import AppKit
import EditorKit
import SwiftUI

/// The application: one workspace window, its model, and the answers to every question the
/// workspace's rules ask (VIEW-WIN-1).
///
/// `Workspace` owns the tab rules and the buffers; this type owns what needs AppKit — sheets, save
/// panels, error alerts, the status text — and the files that arrive from outside.
@MainActor
final class AppModel: ObservableObject {
	/// The one model the window and the app delegate share. A `static let` cannot be deallocated
	/// behind the delegate's back the way a weak reference to an initializer's instance can.
	static let shared = AppModel()

	/// Nil only when the engine cannot be built at all; the window then says so instead of showing
	/// an editor.
	let workspace: Workspace?

	@Published private(set) var status = StatusLine()
	@Published private(set) var title = "Tessera"
	@Published private(set) var isReadOnly = false

	/// Files waiting to open, in arrival order. A request that a question owns the workspace for stays
	/// here and is retried when the gate closes, so a file handed over during a prompt is never lost
	/// (VIEW-OPEN-1's last input).
	private(set) var pendingOpenURLs: [URL] = []

	/// The drain in flight, so a second request joins it instead of starting another one.
	private var pendingOpenDrain: Task<Void, Never>?

	/// True while a drain is taking requests, so two callers — the scheduled drain and the window's
	/// task — never take the same queued path: the second would remove a request it never ran. The gate
	/// already turns a drain that starts while the first one is asking into `OpenOutcome.busy`; this
	/// covers every other interleaving.
	private var isDrainingPendingOpens = false
	/// The event monitor that ends the ⌃Tab walk when Control is released.
	private var modifierMonitor: Any?

	/// The answers the workspace asks for. Nil in the app, which shows sheets; a test passes its own
	/// so a command can be driven without a window.
	private let decisionsOverride: WorkspaceDecisions?
	/// The encoding questions, likewise.
	private let promptsOverride: BufferPrompts?
	/// The panels the commands show, replaceable for the same reason.
	private let panels: AppPanels

	init(
		decisions: WorkspaceDecisions? = nil, prompts: BufferPrompts? = nil,
		panels: AppPanels = .system
	) {
		self.decisionsOverride = decisions
		self.promptsOverride = prompts
		self.panels = panels
		let workspace = Workspace(decisions: .declining)
		self.workspace = workspace
		guard let workspace else { return }

		workspace.onChange = { [weak self] in self?.refresh() }
		// A file handed over while a question owned the workspace opens as soon as the gate closes.
		workspace.onPromptGateClosed = { [weak self] in self?.schedulePendingOpenDrain() }
		workspace.decisions = decisions ?? self.decisions()
		for view in EditorViewID.allCases {
			workspace.pane(view).onNotification = { [weak self] notification in
				guard let self else { return }
				// Clicking into a view focuses it: Notepad++'s active view follows the caret.
				if notification.code == Sci.SCN_FOCUSIN, self.workspace?.activeView != view {
					self.workspace?.activate(view: view)
					Task { await self.workspace?.checkExternalChanges() }
				}
				// A file dropped on the editor: Scintilla accepts file URLs itself and reports each as
				// SCN_URIDROPPED (scintilla/cocoa/ScintillaCocoa.mm:1626-1633).
				if !notification.droppedPaths.isEmpty {
					Task { await self.workspace?.openDroppedFiles(from: notification) }
				}
				self.refreshStatus()
			}
		}
		// ⌃Tab walks the MRU order while Control is held; releasing it ends the walk
		// (`TaskList::TaskListSelectProc`, TaskList.cpp:239-243).
		modifierMonitor = NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
			if !event.modifierFlags.contains(.control) {
				self?.workspace?.endMRUWalk()
			}
			return event
		}
		refresh()
	}

	func refresh() {
		objectWillChange.send()
		refreshStatus()
	}

	// MARK: - External files (VIEW-OPEN-1)

	/// Files reach the app here: the Finder, the Dock, `open -a` and the command line.
	///
	/// While the workspace window does not exist yet — a cold launch from `open -a` or the Finder —
	/// the URLs wait for the window, whose first appearance drains them. Opening before AppKit has
	/// built the window leaves the scene without one, which is why the drain is never started early.
	func queueExternalOpen(_ urls: [URL]) {
		guard !urls.isEmpty else { return }
		pendingOpenURLs.append(contentsOf: urls)
		guard promptWindow != nil else { return }
		schedulePendingOpenDrain()
	}

	/// Opens what is waiting, in the active view and in arrival order.
	///
	/// One path leaves its request queued: a workspace that a question, a panel or the quit owns. The
	/// drain then stops, and the gate closing starts it again, so nothing is lost and nothing is
	/// retried for ever; a request that ran, opened or failed with its own error, is done with and
	/// never runs twice.
	func flushPendingOpens() async {
		guard let workspace, !isDrainingPendingOpens else { return }
		isDrainingPendingOpens = true
		defer { isDrainingPendingOpens = false }
		while let url = pendingOpenURLs.first {
			switch await workspace.openUnlessPrompting(url: url) {
			case .opened:
				guard takeHandledRequest(url) else { return }
				refresh()
			case .failed:
				_ = takeHandledRequest(url)
			case .busy:
				return
			}
		}
	}

	/// Drops the request a drain finished with — and only that one. The queue is the arrival order, so
	/// a request that is not at its head was already handled by another drain and must not be dropped
	/// twice, which would lose the path behind it.
	private func takeHandledRequest(_ url: URL) -> Bool {
		guard pendingOpenURLs.first == url else { return false }
		pendingOpenURLs.removeFirst()
		return true
	}

	/// Starts the drain once, on the next turn: a queued file and a gate closing can arrive together.
	/// Nothing is scheduled for an empty queue, so a question that no file was waiting behind costs
	/// nothing.
	private func schedulePendingOpenDrain() {
		guard !pendingOpenURLs.isEmpty, pendingOpenDrain == nil else { return }
		pendingOpenDrain = Task { @MainActor in
			await flushPendingOpens()
			pendingOpenDrain = nil
		}
	}

	// MARK: - File actions

	/// Save goes through the workspace's own save, so it is refused while a question or a panel owns
	/// the workspace and it holds the gate for as long as its own panels and questions do.
	@discardableResult
	func saveActive() async -> Bool {
		guard let workspace else { return false }
		let saved = await workspace.saveActive()
		refresh()
		return saved
	}

	@discardableResult
	func saveAsActive() async -> Bool {
		guard let workspace, !workspace.isAsking, let buffer = workspace.activeBuffer else {
			return false
		}
		let saved = await workspace.withPromptGate { await saveAs(buffer) }
		refresh()
		return saved
	}

	func saveCopyAsActive() async {
		guard let workspace, !workspace.isAsking, let buffer = workspace.activeBuffer else { return }
		await workspace.withPromptGate {
			guard let url = panels.save(buffer.fileURL?.lastPathComponent ?? buffer.name) else {
				return
			}
			do {
				try buffer.writeCopy(to: url)
			} catch {
				present(error)
			}
		}
	}

	func reloadActiveFromDisk() async {
		guard let workspace, !workspace.isAsking, let buffer = workspace.activeBuffer else { return }
		// The reload's question is asked from inside this gate: closing, opening, saving, moving or
		// quitting cannot run while the buffer waits for its answer.
		await workspace.withPromptGate {
			do {
				try await buffer.reloadFromDisk(
					options: workspace.store.loadOptions, prompts: activePrompts)
			} catch BufferError.untitledHasNoFile {
				// Nothing on disk to reload; Notepad++ does nothing for an untitled buffer.
			} catch {
				present(error)
			}
		}
		refresh()
	}

	/// File > Open: the panel is one prompt-scoped operation, and the files it returns go through the
	/// same routing as the Dock, the Finder and the command line (VIEW-OPEN-1).
	func openFromPanel() async {
		guard let workspace, !workspace.isAsking else { return }
		let urls = await workspace.withPromptGate { await panels.open(promptWindow) }
		guard !urls.isEmpty else { return }
		for url in urls {
			await workspace.open(url: url)
		}
		refresh()
	}

	// MARK: - Encoding menu

	func encodeActive(in mode: UniMode) async {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		await gated {
			try await buffer.encode(
				in: mode, options: workspace.store.loadOptions, prompts: self.activePrompts)
		}
	}

	func encodeActive(inCodePage codePage: Int) async {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		await gated {
			try await buffer.encode(
				inCodePage: codePage, options: workspace.store.loadOptions,
				prompts: self.activePrompts)
		}
	}

	func convertActive(to mode: UniMode) {
		guard let workspace, !workspace.isAsking, let buffer = workspace.activeBuffer else { return }
		perform {
			try buffer.convert(
				to: mode, ansiCodePage: workspace.store.loadOptions.defaultCodePage)
		}
	}

	func convertActiveEOL(to eol: EOLType) {
		guard let workspace, !workspace.isAsking, let buffer = workspace.activeBuffer else { return }
		buffer.convertEOL(to: eol)
		refresh()
	}

	// MARK: - Status bar

	/// Notepad++'s status bar text for the active view: end-of-line format, encoding,
	/// caret/selection and document size (Notepad_plus.cpp:3258-3329, 4592-4700).
	func refreshStatus() {
		guard let workspace, let buffer = workspace.activeBuffer else {
			status = StatusLine()
			title = "Tessera"
			isReadOnly = false
			return
		}
		let editor = workspace.pane(workspace.activeView).editor
		let caret = editor.send(Sci.SCI_GETCURRENTPOS)
		let line = editor.send(Sci.SCI_LINEFROMPOSITION, wParam: caret) + 1
		let column = editor.send(Sci.SCI_GETCOLUMN, wParam: caret) + 1
		let length = editor.send(Sci.SCI_GETLENGTH)
		let lines = editor.send(Sci.SCI_GETLINECOUNT)

		let selectionStart = editor.send(Sci.SCI_GETSELECTIONSTART)
		let selectionEnd = editor.send(Sci.SCI_GETSELECTIONEND)
		let position: String
		if selectionStart == selectionEnd {
			position = "Ln: \(Self.commafy(line))    Col: \(Self.commafy(column))"
				+ "    Pos: \(Self.commafy(caret + 1))"
		} else {
			let characters = editor.send(
				Sci.SCI_COUNTCHARACTERS, wParam: selectionStart, lParam: selectionEnd)
			let selectedLines =
				editor.send(Sci.SCI_LINEFROMPOSITION, wParam: selectionEnd)
				- editor.send(Sci.SCI_LINEFROMPOSITION, wParam: selectionStart) + 1
			position = "Ln: \(Self.commafy(line))    Col: \(Self.commafy(column))"
				+ "    Sel: \(Self.commafy(characters)) | \(Self.commafy(selectedLines))"
		}

		status = StatusLine(
			eol: buffer.eol.displayName,
			encoding: buffer.encoding.displayName,
			position: position,
			size: "length: \(Self.commafy(length))    lines: \(Self.commafy(lines))")
		title = buffer.windowTitle
		isReadOnly = buffer.isReadOnly
	}

	/// `commafyInt` (Notepad_plus.cpp:4592): thousands separators, as Notepad++ shows counts.
	private static func commafy(_ value: Int) -> String {
		value.formatted(.number.grouping(.automatic))
	}

	// MARK: - Decisions

	/// The answers the workspace's rules ask for. Every prompt is a sheet on the workspace window.
	private func decisions() -> WorkspaceDecisions {
		WorkspaceDecisions(
			saveBeforeClose: { [weak self] buffer in
				guard let self else { return .cancel }
				switch await self.askToSave(buffer) {
				case .save: return .save
				case .discard: return .discard
				case .cancel: return .cancel
				}
			},
			saveBeforeCloseMany: { [weak self] buffer, isMulti in
				await self?.askToSaveMany(buffer, isMulti: isMulti) ?? .cancel
			},
			save: { [weak self] buffer in
				guard let self else { return false }
				return try await self.save(buffer)
			},
			reloadModified: { [weak self] buffer in
				await self?.askToReload(buffer) ?? false
			},
			keepDeletedFile: { [weak self] buffer in
				await self?.askToKeepDeletedFile(buffer) ?? true
			},
			createMissingFile: { [weak self] url in
				await self?.askToCreateFile(url) ?? false
			},
			reportError: { [weak self] error in
				self?.present(error)
			})
	}

	/// The encoding questions the encoding menu and Reload from Disk ask: a test's answers when it
	/// passed some, the sheets otherwise.
	private var activePrompts: BufferPrompts { promptsOverride ?? encodingPrompts() }

	/// The interactive answers the encoding menu needs.
	private func encodingPrompts() -> BufferPrompts {
		BufferPrompts(
			saveCurrentModification: { [weak self] in
				await self?.ask(
					message: "Save Current Modification",
					text: "You should save the current modification.\nAll the saved modifications cannot be undone.\n\nContinue?"
				) ?? false
			},
			loseUndoAbility: { [weak self] in
				await self?.ask(
					message: "Lose Undo Ability Warning",
					text: "You should save the current modification.\nAll the saved modifications cannot be undone.\n\nContinue?"
				) ?? false
			},
			reloadLosingChanges: { [weak self] in
				await self?.ask(
					message: "Reload",
					text: "Are you sure you want to reload the current file and lose the changes made in Tessera?"
				) ?? false
			},
			// The buffer being re-encoded saves itself, not whichever tab is active
			// (NppCommands.cpp:3036-3089).
			save: { [weak self] buffer in
				guard let self else { return false }
				return try await self.save(buffer)
			})
	}

	// MARK: - Saving, shared by the menus, the encoding prompts and the quit check

	/// Save. A read-only buffer, or a save the file system refused, routes to Save As.
	func save(_ buffer: Buffer) async throws -> Bool {
		if buffer.needsSaveAs {
			return await saveAs(buffer)
		}
		do {
			try buffer.save()
			refresh()
			return true
		} catch let failure as DocumentIOError {
			switch failure {
			case .directoryNotWritable, .notEnoughRoom, .notWritable:
				// ENC-SAVE-1: the original stays untouched and the buffer dirty; offer Save As.
				guard offerSaveAs(after: failure) else { return false }
				return await saveAs(buffer)
			default:
				throw failure
			}
		}
	}

	func saveAs(_ buffer: Buffer) async -> Bool {
		guard let url = panels.save(buffer.fileURL?.lastPathComponent ?? buffer.name) else {
			return false
		}
		// Save As onto a path another buffer already holds is refused, and that buffer is activated
		// instead (`fileSaveAs`, NppIO.cpp:2048-2087).
		guard await workspace?.canSave(buffer, to: url) ?? true else { return false }
		do {
			try buffer.save(to: url)
			refresh()
			return true
		} catch {
			present(error)
			return false
		}
	}

	// MARK: - Prompts

	/// The Save / Don't Save / Cancel question (VIEW-CLOSE-1 step 2), used by closing a tab and by
	/// quitting.
	func askToSave(_ buffer: Buffer) async -> TerminationPlan.Answer {
		guard let window = promptWindow else { return .cancel }
		let alert = NSAlert()
		alert.messageText = "Save file “\(buffer.name)”?"
		alert.informativeText = "Your changes will be lost if you don't save them."
		alert.addButton(withTitle: "Save")
		alert.addButton(withTitle: "Don't Save")
		alert.addButton(withTitle: "Cancel")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				switch response {
				case .alertFirstButtonReturn: continuation.resume(returning: .save)
				case .alertSecondButtonReturn: continuation.resume(returning: .discard)
				default: continuation.resume(returning: .cancel)
				}
			}
		}
	}

	/// The same question for the Close All family, which adds *Yes to all* and *No to all* when more
	/// than one buffer is dirty (`DoSaveOrNotBox`, NppIO.cpp:1223-1231).
	func askToSaveMany(_ buffer: Buffer, isMulti: Bool) async -> SaveManyDecision {
		guard let window = promptWindow else { return .cancel }
		let alert = NSAlert()
		alert.messageText = "Save file “\(buffer.name)”?"
		alert.informativeText = "Your changes will be lost if you don't save them."
		alert.addButton(withTitle: "Save")
		alert.addButton(withTitle: "Don't Save")
		alert.addButton(withTitle: "Cancel")
		if isMulti {
			alert.addButton(withTitle: "Yes to All")
			alert.addButton(withTitle: "No to All")
		}
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				switch response {
				case .alertFirstButtonReturn: continuation.resume(returning: .save)
				case .alertSecondButtonReturn: continuation.resume(returning: .discard)
				case .alertThirdButtonReturn: continuation.resume(returning: .cancel)
				case NSApplication.ModalResponse(rawValue: 1003):
					continuation.resume(returning: .saveAll)
				case NSApplication.ModalResponse(rawValue: 1004):
					continuation.resume(returning: .discardAll)
				default: continuation.resume(returning: .cancel)
				}
			}
		}
	}

	/// *"<path>" This file has been modified by another program. Do you want to reload it?*
	/// A dirty buffer gets the longer wording with **No** as the default (Notepad_plus.cpp:2650-2668).
	private func askToReload(_ buffer: Buffer) async -> Bool {
		guard let window = promptWindow else { return false }
		let path = buffer.fileURL?.path ?? buffer.name
		let alert = NSAlert()
		alert.messageText = buffer.isDirty
			? "“\(path)” This file has been modified by another program.\nDo you want to reload it and lose the changes made in Tessera?"
			: "“\(path)” This file has been modified by another program.\nDo you want to reload it?"
		alert.addButton(withTitle: "Yes")
		let no = alert.addButton(withTitle: "No")
		if buffer.isDirty {
			alert.buttons.first?.keyEquivalent = ""
			no.keyEquivalent = "\r"
		}
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				continuation.resume(returning: response == .alertFirstButtonReturn)
			}
		}
	}

	/// *The file "<path>" doesn't exist anymore. Keep this file in editor?*
	private func askToKeepDeletedFile(_ buffer: Buffer) async -> Bool {
		guard let window = promptWindow else { return true }
		let alert = NSAlert()
		alert.messageText =
			"The file “\(buffer.fileURL?.path ?? buffer.name)” doesn't exist anymore.\nKeep this file in editor?"
		alert.addButton(withTitle: "Yes")
		alert.addButton(withTitle: "No")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				continuation.resume(returning: response == .alertFirstButtonReturn)
			}
		}
	}

	/// *"<path>" doesn't exist. Create it?* (VIEW-OPEN-1 step 2)
	private func askToCreateFile(_ url: URL) async -> Bool {
		guard let window = promptWindow else { return false }
		let alert = NSAlert()
		alert.messageText = "“\(url.path)” doesn't exist. Create it?"
		alert.addButton(withTitle: "Yes")
		alert.addButton(withTitle: "No")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				continuation.resume(returning: response == .alertFirstButtonReturn)
			}
		}
	}

	private func ask(message: String, text: String) async -> Bool {
		guard let window = promptWindow else { return false }
		let alert = NSAlert()
		alert.messageText = message
		alert.informativeText = text
		alert.addButton(withTitle: "Yes")
		alert.addButton(withTitle: "No")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				continuation.resume(returning: response == .alertFirstButtonReturn)
			}
		}
	}

	private func offerSaveAs(after failure: DocumentIOError) -> Bool {
		guard promptWindow != nil else { return false }
		let alert = NSAlert()
		alert.messageText = "The file could not be replaced."
		alert.informativeText = failure.errorDescription ?? ""
		alert.addButton(withTitle: "Save As…")
		alert.addButton(withTitle: "Cancel")
		return alert.runModal() == .alertFirstButtonReturn
	}

	/// The workspace window, so a prompt always has a sheet host even when the app is not active.
	var promptWindow: NSWindow? {
		NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first { $0.isVisible }
	}

	/// A save that failed during the quit is shown before the quit is cancelled, never swallowed
	/// (VIEW-QUIT-1 step 3).
	func presentForQuit(_ error: Error) {
		present(error)
	}

	private func present(_ error: Error) {
		guard let window = promptWindow else {
			NSAlert(error: error).runModal()
			return
		}
		let alert = NSAlert(error: error)
		alert.beginSheetModal(for: window)
	}

	private func perform(_ action: () throws -> Void) {
		do {
			try action()
		} catch {
			present(error)
		}
		refresh()
	}

	/// Runs one command inside the workspace's prompt gate: what it asks, and any panel it shows,
	/// owns the workspace until it returns, and a failure is shown rather than swallowed.
	private func gated(_ action: () async throws -> Void) async {
		guard let workspace, !workspace.isAsking else { return }
		await workspace.withPromptGate {
			do {
				try await action()
			} catch {
				self.present(error)
			}
		}
		refresh()
	}

	// MARK: - Quit

	/// Starts the quit: every dirty buffer's question and save, inside the workspace's prompt gate.
	///
	/// The gate is taken synchronously, before this returns, because the app delegate answers
	/// `applicationShouldTerminate` with `.terminateLater` and must own the workspace from that
	/// moment; otherwise a menu command could run before the first question (VIEW-QUIT-1).
	///
	/// Nil when a question, a panel or another quit already owns the workspace, and the quit is then
	/// cancelled instead of stacking a second one. The returned operation releases the gate itself.
	func beginQuit() -> (() async -> Bool)? {
		guard let workspace, workspace.beginPromptGate() else { return nil }
		return {
			defer { workspace.endPromptGate() }
			return await TerminationPlan.shouldTerminate(
				dirtyBuffers: workspace.store.buffers.filter(\.isDirty),
				ask: { [weak self] buffer in await self?.askToSave(buffer) ?? .cancel },
				save: { [weak self] buffer in
					guard let self else { return false }
					return try await self.save(buffer)
				},
				reportError: { [weak self] error in self?.presentForQuit(error) })
		}
	}
}

// MARK: - Application

@main
struct TesseraApp: App {
	@StateObject private var app = AppModel.shared
	@NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

	var body: some Scene {
		// One window (VIEW-WIN-1). macOS window tabbing is off and the tabs are Notepad++'s two tab
		// bars inside this window; opening a file adds a tab, never a window.
		Window("Tessera", id: "workspace") {
			WorkspaceWindow(app: app)
		}
		.defaultSize(width: 1100, height: 720)
		// Tessera restores its own workspace in M2b. AppKit's restoration would otherwise add a second
		// window sharing the launch window's identity.
		.restorationBehavior(.disabled)
		.commands {
			WorkspaceCommands(app: app)
			EncodingCommands(app: app)
		}
	}
}

/// Receives files from the Finder, the Dock, `open -a` and the command line, and decides whether the
/// app may quit. Both answers are asynchronous: the prompts are sheets, so quitting answers
/// `.terminateLater` and replies once every question has an answer.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
	/// The Finder, the Dock and `open -a` deliver files here, cold and warm.
	func application(_ application: NSApplication, open urls: [URL]) {
		AppModel.shared.queueExternalOpen(urls)
	}

	func applicationDidFinishLaunching(_ notification: Notification) {
		// Plain paths on the command line are files to open (VIEW-OPEN-1's last input).
		let urls = CommandLineFiles.paths(
			in: Array(CommandLine.arguments.dropFirst()),
			currentDirectory: FileManager.default.currentDirectoryPath)
		AppModel.shared.queueExternalOpen(urls)
	}

	func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
		// The quit owns the workspace from this call on: a question, a panel or another quit cannot
		// start while its own questions wait for answers (VIEW-QUIT-1 steps 1-3). Snapshots, which
		// let a quit skip those questions, are M2b.
		guard AppModel.shared.workspace != nil else { return .terminateNow }
		guard let quit = AppModel.shared.beginQuit() else { return .terminateCancel }
		Task { @MainActor in
			let shouldQuit = await quit()
			sender.reply(toApplicationShouldTerminate: shouldQuit)
		}
		return .terminateLater
	}
}
