import AppKit
import EditorKit
import SwiftUI

/// One document window: the editor, the status bar, and the window bookkeeping a Mac app needs.
struct DocumentWindow: View {
	@ObservedObject var app: AppModel
	let documentID: DocumentID

	@State private var session: DocumentSession?
	@Environment(\.openWindow) private var openWindow
	@Environment(\.colorScheme) private var colorScheme

	/// The session exists before the first render, so the window's content never flips from a
	/// placeholder to the editor (which made SwiftUI drop and recreate it) and the buffer stays in
	/// the workspace for the app's bookkeeping.
	init(app: AppModel, documentID: DocumentID) {
		self.app = app
		self.documentID = documentID
		_session = State(initialValue: app.session(for: documentID))
	}

	var body: some View {
		Group {
			if let session {
				DocumentContent(session: session, colorScheme: colorScheme, app: app)
			} else {
				Text("The editing engine could not be created.")
					.foregroundStyle(.secondary)
					.frame(minWidth: 400, minHeight: 200)
			}
		}
		.onAppear {
			session?.applyLanguage()
			session?.refreshStatus()
		}
		// Files delivered by the Finder, the Dock, `open -a` or the command line wait for this:
		// only a window can open another one.
		.task(id: app.hasPendingOpenURLs) {
			await app.flushPendingOpens(front: session, open: openWindow)
		}
	}
}

/// The editor and its status bar, for a window that has a document.
private struct DocumentContent: View {
	@ObservedObject var session: DocumentSession
	let colorScheme: ColorScheme
	let app: AppModel

	var body: some View {
		VStack(spacing: 0) {
			EditorSurface(session: session, colorScheme: colorScheme)
			Divider()
			StatusBar(session: session)
		}
		.navigationTitle(session.title)
		.focusedSceneValue(\.documentSession, session)
		.background(WindowConfigurator(session: session, app: app))
	}
}

/// Notepad++'s status bar text: end-of-line format, encoding, caret/selection and document size
/// (Notepad_plus.cpp:3258-3329 and 4592-4700).
struct StatusBar: View {
	@ObservedObject var session: DocumentSession

	var body: some View {
		HStack(spacing: 14) {
			Text(session.status.position)
			Spacer(minLength: 12)
			Text(session.status.size)
			Text(session.status.eol)
			Text(session.status.encoding)
			if session.isReadOnly {
				Text("read-only")
			}
		}
		.font(.system(size: 11))
		.foregroundStyle(.secondary)
		.lineLimit(1)
		.padding(.horizontal, 12)
		// macOS rounds a window's bottom corners; keep the text clear of them.
		.padding(.top, 4)
		.padding(.bottom, 9)
		.background(.bar)
		.accessibilityElement(children: .combine)
		.accessibilityLabel("Document status")
	}
}

// MARK: - Window bookkeeping

/// Gives the window the identity the app matches on, keeps its title in step, and asks before a
/// dirty document is closed, whether by ⌘W or by the close button.
private struct WindowConfigurator: NSViewRepresentable {
	let session: DocumentSession
	let app: AppModel

	final class Coordinator {
		var guardDelegate: WindowCloseGuard?
		var originalDelegate: NSWindowDelegate?
	}

	func makeCoordinator() -> Coordinator {
		Coordinator()
	}

	func makeNSView(context: Context) -> WindowReader {
		let reader = WindowReader()
		reader.onWindow = { window in configure(window, coordinator: context.coordinator) }
		return reader
	}

	func updateNSView(_ nsView: WindowReader, context: Context) {
		nsView.window?.title = session.title
	}

	private func configure(_ window: NSWindow, coordinator: Coordinator) {
		window.identifier = NSUserInterfaceItemIdentifier(session.id.identifierString)
		window.title = session.title
		guard coordinator.guardDelegate == nil else { return }

		let guardDelegate = WindowCloseGuard()
		coordinator.originalDelegate = window.delegate
		guardDelegate.original = window.delegate
		guardDelegate.window = window
		guardDelegate.session = { [weak session] in session }
		coordinator.guardDelegate = guardDelegate
		window.delegate = guardDelegate
	}
}

private final class WindowReader: NSView {
	var onWindow: ((NSWindow) -> Void)?

	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		if let window {
			onWindow?(window)
		}
	}
}

/// Sits between SwiftUI and its window: `windowShouldClose` asks this app, and everything else is
/// forwarded to the delegate SwiftUI installed.
private nonisolated final class WindowCloseGuard: NSObject, NSWindowDelegate {
	weak var original: NSWindowDelegate?
	weak var window: NSWindow?
	var session: (@MainActor () -> DocumentSession?)?

	/// Set once the user approved closing a dirty document, so the second `performClose` passes.
	@MainActor private var closeApproved = false

	override func responds(to selector: Selector!) -> Bool {
		super.responds(to: selector) || (original?.responds(to: selector) ?? false)
	}

	override func forwardingTarget(for selector: Selector!) -> Any? {
		if original?.responds(to: selector) == true {
			return original
		}
		return super.forwardingTarget(for: selector)
	}

	// AppKit delivers window delegate messages on the main thread.
	func windowShouldClose(_ sender: NSWindow) -> Bool {
		MainActor.assumeIsolated {
			guard let session = session?() else { return true }
			if closeApproved || !session.buffer.isDirty {
				return true
			}
			// The prompt is a sheet, so it cannot answer here: refuse this attempt and close the
			// window again once the user has decided.
			Task { @MainActor in
				guard await session.confirmClose() else { return }
				closeApproved = true
				sender.performClose(nil)
			}
			return false
		}
	}

	func windowWillClose(_ notification: Notification) {
		MainActor.assumeIsolated {
			session?()?.windowDidClose()
		}
		original?.windowWillClose?(notification)
	}
}
