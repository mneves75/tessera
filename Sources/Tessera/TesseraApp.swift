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

	/// Files waiting for a window that can open them.
	private var pendingOpenURLs: [URL] = []

	init() {
		let workspace = Workspace(decisions: .declining)
		self.workspace = workspace
		guard let workspace else { return }

		workspace.onChange = { [weak self] in self?.refresh() }
		workspace.decisions = decisions()
		for view in EditorViewID.allCases {
			workspace.pane(view).onNotification = { [weak self] notification in
				guard let self else { return }
				// Clicking into a view focuses it: Notepad++'s active view follows the caret.
				if notification.code == Sci.SCN_FOCUSIN, self.workspace?.activeView != view {
					self.workspace?.activate(view: view)
					Task { await self.workspace?.checkExternalChanges() }
				}
				self.refreshStatus()
			}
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
		Task { await flushPendingOpens() }
	}

	/// Opens everything that is waiting, in the active view.
	func flushPendingOpens() async {
		guard let workspace, !pendingOpenURLs.isEmpty else { return }
		let urls = pendingOpenURLs
		pendingOpenURLs = []
		for url in urls {
			await workspace.open(url: url)
		}
		refresh()
	}

	// MARK: - File actions

	@discardableResult
	func saveActive() async -> Bool {
		guard let workspace else { return false }
		guard let buffer = workspace.activeBuffer else { return true }
		do {
			let saved = try await save(buffer)
			refresh()
			return saved
		} catch {
			present(error)
			return false
		}
	}

	@discardableResult
	func saveAsActive() async -> Bool {
		guard let workspace, let buffer = workspace.activeBuffer else { return false }
		let saved = await saveAs(buffer)
		refresh()
		return saved
	}

	func saveCopyAsActive() {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		guard let url = runSavePanel(
			suggestedName: buffer.fileURL?.lastPathComponent ?? buffer.name) else { return }
		do {
			try buffer.writeCopy(to: url)
		} catch {
			present(error)
		}
	}

	func reloadActiveFromDisk() async {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		do {
			try await buffer.reloadFromDisk(
				options: workspace.store.loadOptions, prompts: encodingPrompts())
		} catch BufferError.untitledHasNoFile {
			// Nothing on disk to reload; Notepad++ does nothing for an untitled buffer.
		} catch {
			present(error)
		}
		refresh()
	}

	// MARK: - Encoding menu

	func encodeActive(in mode: UniMode) {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		performAsync {
			try await buffer.encode(
				in: mode, options: workspace.store.loadOptions, prompts: self.encodingPrompts())
		}
	}

	func encodeActive(inCodePage codePage: Int) {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		performAsync {
			try await buffer.encode(
				inCodePage: codePage, options: workspace.store.loadOptions,
				prompts: self.encodingPrompts())
		}
	}

	func convertActive(to mode: UniMode) {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
		perform {
			try buffer.convert(
				to: mode, ansiCodePage: workspace.store.loadOptions.defaultCodePage)
		}
	}

	func convertActiveEOL(to eol: EOLType) {
		guard let workspace, let buffer = workspace.activeBuffer else { return }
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
			save: { [weak self] in
				guard let self, let buffer = self.workspace?.activeBuffer else { return false }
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
		guard let url = runSavePanel(suggestedName: buffer.fileURL?.lastPathComponent ?? buffer.name)
		else {
			return false
		}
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

	private func runSavePanel(suggestedName: String) -> URL? {
		let panel = NSSavePanel()
		panel.nameFieldStringValue = suggestedName
		panel.canCreateDirectories = true
		return panel.runModal() == .OK ? panel.url : nil
	}

	/// The workspace window, so a prompt always has a sheet host even when the app is not active.
	var promptWindow: NSWindow? {
		NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first { $0.isVisible }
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

	private func performAsync(_ action: @escaping () async throws -> Void) {
		Task { @MainActor in
			do {
				try await action()
			} catch {
				self.present(error)
			}
			self.refresh()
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
		// M1's quit check over every dirty buffer. Snapshots, which let a quit skip the prompts,
		// are M2b (VIEW-QUIT-1 steps 1-3).
		guard let workspace = AppModel.shared.workspace else { return .terminateNow }
		let dirtyBuffers = workspace.store.buffers.filter(\.isDirty)
		guard !dirtyBuffers.isEmpty else { return .terminateNow }

		Task { @MainActor in
			let shouldQuit = await TerminationPlan.shouldTerminate(
				dirtyBuffers: dirtyBuffers,
				ask: { buffer in await AppModel.shared.askToSave(buffer) },
				save: { buffer in try await AppModel.shared.save(buffer) })
			sender.reply(toApplicationShouldTerminate: shouldQuit)
		}
		return .terminateLater
	}
}
