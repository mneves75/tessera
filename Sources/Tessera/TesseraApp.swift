import AppKit
import EditorKit
import SwiftUI

/// The application's documents and their windows.
///
/// One `Workspace` numbers untitled buffers and owns them; a `DocumentSession` is one window's view
/// of one buffer. Window identity is a `DocumentID` so every Open/New gets its own window, and the
/// menu commands reach the focused window through `FocusedValue`.
@MainActor
final class AppModel: ObservableObject {
	let workspace = Workspace()

	private var sessions: [DocumentID: DocumentSession] = [:]
	/// A buffer prepared by a menu action for a window that does not exist yet.
	private var prepared: [DocumentID: Buffer] = [:]

	var openSessions: [DocumentSession] { Array(sessions.values) }

	/// Creates the buffer for a new window and remembers it until the window appears.
	func prepareNewDocument() throws -> DocumentID {
		let id = DocumentID()
		prepared[id] = try workspace.newDocument()
		return id
	}

	/// Prepares a window for `url`. Returns nil when a window already shows that file, and brings
	/// that window forward instead (Notepad++ focuses an open file rather than opening it twice).
	func prepareOpen(url: URL) throws -> DocumentID? {
		let standardized = url.standardizedFileURL
		if let existing = sessions.values.first(where: {
			$0.buffer.fileURL?.standardizedFileURL == standardized
		}) {
			focus(existing)
			return nil
		}
		let id = DocumentID()
		prepared[id] = try workspace.open(url: standardized)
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
}

@main
struct TesseraApp: App {
	@StateObject private var app = AppModel()
	@NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

	var body: some Scene {
		WindowGroup(id: "document", for: DocumentID.self) { $documentID in
			DocumentWindow(app: app, documentID: documentID ?? DocumentID())
		}
		.defaultSize(width: 960, height: 680)
		.commands {
			DocumentCommands(app: app)
			EncodingCommands()
		}
	}
}

/// Confirms unsaved work on quit. Notepad++'s session rules (remember session, snapshots) are M2;
/// until then quitting asks per dirty buffer instead of losing edits.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
	var model: AppModel?

	func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
		guard let model else { return .terminateNow }
		for session in model.openSessions where session.buffer.isDirty {
			model.focus(session)
			if !session.confirmClose() {
				return .terminateCancel
			}
		}
		return .terminateNow
	}
}
