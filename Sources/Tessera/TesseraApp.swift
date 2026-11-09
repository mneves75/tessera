import AppKit
import EditorKit
import SwiftUI

/// The application's documents and their windows.
///
/// One `Workspace` numbers untitled buffers and owns them; a `DocumentSession` is one window's view
/// of one buffer. Window identity is a `DocumentID` so every Open/New gets its own window, and the
/// menu commands reach the focused window through `FocusedValue`. Every way a file can arrive —
/// File > Open, the Finder, the Dock, `open -a`, the command line — goes through `open(urls:)`,
/// which applies VIEW-OPEN-1.
@MainActor
final class AppModel: ObservableObject {
	/// The one model the windows and the app delegate share. A `static let` cannot be deallocated
	/// behind the delegate's back the way a weak reference to an initializer's instance can.
	static let shared = AppModel()

	/// SwiftUI opens the launch window without a scene value. It still needs one identity for its
	/// whole life: a fresh `DocumentID()` per render would give the window a new session (and a new
	/// buffer) every time it redrew.
	static let launchWindowID = DocumentID(
		uuid: UUID(uuidString: "00000000-0000-0000-0000-000000000001")!)

	let workspace = Workspace()

	private var sessions: [DocumentID: DocumentSession] = [:]
	/// A buffer prepared by a menu action for a window that does not exist yet.
	private var prepared: [DocumentID: Buffer] = [:]
	/// Files waiting for a scene that can open windows.
	private var pendingOpenURLs: [URL] = []

	init() {}

	var openSessions: [DocumentSession] { Array(sessions.values) }

	/// The session of the key window, which is the "front window" of VIEW-OPEN-1.
	var keySession: DocumentSession? {
		guard let key = NSApp.keyWindow ?? NSApp.mainWindow,
			let identifier = key.identifier?.rawValue
		else {
			return nil
		}
		return sessions.values.first { $0.id.identifierString == identifier }
	}

	// MARK: - Window preparation

	/// Creates the buffer for a new window and remembers it until the window appears.
	func prepareNewDocument() throws -> DocumentID {
		let id = DocumentID()
		prepared[id] = try workspace.newDocument()
		return id
	}

	/// Prepares a window for `url`. Returns nil when a buffer already holds that file.
	func prepareOpen(url: URL) throws -> DocumentID? {
		guard session(holding: url) == nil else { return nil }
		let id = DocumentID()
		prepared[id] = try workspace.open(url: url.standardizedFileURL)
		return id
	}

	/// The session for a window, created on first appearance. Nil only when the engine cannot create
	/// a document at all, which the window then reports instead of showing an editor.
	func session(for id: DocumentID) -> DocumentSession? {
		if let existing = sessions[id] {
			return existing
		}
		let buffer: Buffer
		if let preparedBuffer = prepared.removeValue(forKey: id) {
			buffer = preparedBuffer
		} else if let created = try? workspace.newDocument() {
			buffer = created
		} else {
			return nil
		}
		let session = DocumentSession(id: id, buffer: buffer, workspace: workspace)
		sessions[id] = session
		return session
	}

	func forget(_ id: DocumentID) {
		sessions.removeValue(forKey: id)
	}

	func session(holding url: URL) -> DocumentSession? {
		sessions.values.first { session in
			guard let bufferURL = session.buffer.fileURL else { return false }
			return DocumentOpener.samePath(
				bufferURL, url, caseInsensitive: comparesCaseInsensitively(url))
		}
	}

	func session(holding buffer: Buffer) -> DocumentSession? {
		sessions.values.first { $0.buffer === buffer }
	}

	/// Brings the window that shows this session to the front.
	func focus(_ session: DocumentSession) {
		let identifier = session.id.identifierString
		for window in NSApp.windows where window.identifier?.rawValue == identifier {
			window.makeKeyAndOrderFront(nil)
			return
		}
	}

	func window(for session: DocumentSession) -> NSWindow? {
		let identifier = session.id.identifierString
		return NSApp.windows.first { $0.identifier?.rawValue == identifier }
	}

	// MARK: - Opening files (VIEW-OPEN-1)

	/// Files reach the app here: Finder, Dock, `open -a`, the command line. They wait until a window
	/// exists, then go through the same routing as File > Open.
	func queueExternalOpen(_ urls: [URL]) {
		pendingOpenURLs.append(contentsOf: urls)
	}

	var hasPendingOpenURLs: Bool { !pendingOpenURLs.isEmpty }

	/// Drains the queue. Called from the window that can open new scenes.
	func flushPendingOpens(front: DocumentSession?, open: OpenWindowAction) async {
		guard !pendingOpenURLs.isEmpty else { return }
		let urls = pendingOpenURLs
		pendingOpenURLs = []
		await openFiles(urls: urls, front: front, open: open)
	}

	/// VIEW-OPEN-1 for every source: an already-open file focuses its window, a clean untitled
	/// front window is replaced, anything else gets a new window, and a missing file asks first.
	func openFiles(urls: [URL], front: DocumentSession?, open: OpenWindowAction) async {
		var frontSession = front
		for url in urls {
			frontSession = await openOne(url, front: frontSession, open: open)
		}
	}

	private func openOne(
		_ url: URL, front: DocumentSession?, open: OpenWindowAction
	) async -> DocumentSession? {
		let frontSession = front ?? keySession
		let plan = DocumentOpener.plan(
			for: url,
			in: DocumentOpener.Environment(
				openFileURLs: openSessions.compactMap(\.buffer.fileURL),
				frontBufferCanBeReplaced: frontSession?.canReplaceOnOpen ?? false,
				fileExists: { FileManager.default.fileExists(atPath: $0.path) },
				directoryExists: { url in
					var isDirectory: ObjCBool = false
					return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory)
						&& isDirectory.boolValue
				},
				comparesCaseInsensitively: comparesCaseInsensitively(url)))

		switch plan {
		case let .focus(existing):
			if let session = session(holding: existing) {
				focus(session)
				return session
			}
			return frontSession

		case let .replaceFront(url):
			guard let frontSession else { break }
			do {
				try frontSession.openReplacingUntitled(url: url)
				focus(frontSession)
			} catch {
				NSAlert(error: error).runModal()
			}
			return frontSession

		case let .newWindow(url):
			do {
				guard let id = try prepareOpen(url: url) else { return frontSession }
				open(value: id)
			} catch {
				NSAlert(error: error).runModal()
			}
			return frontSession

		case let .askToCreate(url):
			guard askToCreate(url) else { return frontSession }
			guard FileManager.default.createFile(atPath: url.path, contents: nil) else {
				NSAlert(error: DocumentOpenError.notReadable(
					path: url.path, reason: "the file could not be created")).runModal()
				return frontSession
			}
			return await openOne(url, front: frontSession, open: open)

		case let .failure(error):
			NSAlert(error: error).runModal()
			return frontSession
		}

		return frontSession
	}

	private func askToCreate(_ url: URL) -> Bool {
		let alert = NSAlert()
		alert.messageText = "“\(url.path)” doesn't exist. Create it?"
		alert.addButton(withTitle: "Yes")
		alert.addButton(withTitle: "No")
		return alert.runModal() == .alertFirstButtonReturn
	}

	private func comparesCaseInsensitively(_ url: URL) -> Bool {
		let values = try? url.deletingLastPathComponent().resourceValues(
			forKeys: [.volumeSupportsCaseSensitiveNamesKey])
		return values?.volumeSupportsCaseSensitiveNames == false
	}

	// MARK: - Quitting

	/// The Save / Don't Save / Cancel question for a buffer, asked on its own window.
	func askToSave(_ buffer: Buffer) async -> TerminationPlan.Answer {
		guard let session = session(holding: buffer) else { return .cancel }
		return await session.askToSave(buffer)
	}

	func save(_ buffer: Buffer) async -> Bool {
		guard let session = session(holding: buffer) else { return false }
		return await session.save()
	}
}

@main
struct TesseraApp: App {
	@StateObject private var app = AppModel.shared
	@NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

	var body: some Scene {
		WindowGroup(id: "document", for: DocumentID.self) { $documentID in
			DocumentWindow(app: app, documentID: documentID ?? AppModel.launchWindowID)
		}
		.defaultSize(width: 960, height: 680)
		// One window per document, restored by Tessera's own session support in M2: AppKit's window
		// restoration would otherwise add a second window that shares the launch window's identity.
		.restorationBehavior(.disabled)
		.commands {
			DocumentCommands(app: app)
			EncodingCommands()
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
		let model = AppModel.shared
		let dirtyBuffers = model.openSessions.map(\.buffer).filter(\.isDirty)
		guard !dirtyBuffers.isEmpty else { return .terminateNow }

		Task { @MainActor in
			let shouldQuit = await TerminationPlan.shouldTerminate(
				dirtyBuffers: dirtyBuffers,
				ask: { buffer in await model.askToSave(buffer) },
				save: { buffer in await model.save(buffer) })
			sender.reply(toApplicationShouldTerminate: shouldQuit)
		}
		return .terminateLater
	}
}
