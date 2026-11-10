import AppKit
import EditorKit
import SwiftUI

/// The status bar's four sections, formatted the way `Notepad_plus::updateStatusBar` and
/// `setDisplayFormat`/`setUniModeText` format them (Notepad_plus.cpp:3258-3329, 4592-4700).
struct StatusLine: Equatable {
	var eol = ""
	var encoding = ""
	var position = "Ln: 1    Col: 1    Pos: 1"
	var size = "length: 0    lines: 1"
}

/// Notepad++'s window: two views side by side, each with its own tab bar, and the active view's
/// status bar (VIEW-WIN-1, VIEW-TAB-1).
struct WorkspaceWindow: View {
	@ObservedObject var app: AppModel
	@Environment(\.colorScheme) private var colorScheme

	var body: some View {
		Group {
			if let workspace = app.workspace {
				WorkspaceContent(app: app, workspace: workspace, colorScheme: colorScheme)
			} else {
				Text("The editing engine could not be created.")
					.foregroundStyle(.secondary)
					.frame(minWidth: 400, minHeight: 200)
			}
		}
	}
}

private struct WorkspaceContent: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	let colorScheme: ColorScheme

	var body: some View {
		VStack(spacing: 0) {
			HStack(spacing: 0) {
				// Either view can be hidden (`canHideView`): the other one then fills the window.
				if workspace.isVisible(.main) {
					EditorColumn(app: app, workspace: workspace, view: .main, colorScheme: colorScheme)
				}
				if workspace.isVisible(.main) && workspace.isVisible(.sub) {
					Divider()
				}
				if workspace.isVisible(.sub) {
					EditorColumn(app: app, workspace: workspace, view: .sub, colorScheme: colorScheme)
				}
			}
			Divider()
			StatusBar(status: app.status, isReadOnly: app.isReadOnly)
		}
		.navigationTitle(app.title)
		.background(WindowConfigurator(app: app))
		// VIEW-EXT-1: check the files on app activation; there is no file-system watcher.
		.onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
			Task { await app.workspace?.checkExternalChanges() }
		}
		.task { await app.flushPendingOpens() }
	}
}

/// One of the two views: its tab bar, its editor, and the drop targets that move or clone a tab
/// into it.
private struct EditorColumn: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	let view: EditorViewID
	let colorScheme: ColorScheme

	var body: some View {
		VStack(spacing: 0) {
			TabBar(app: app, workspace: workspace, view: view)
			EditorPaneView(pane: workspace.pane(view), colorScheme: colorScheme)
				.onTapGesture {
					workspace.activate(view: view)
				}
				.onDrop(
					of: [.plainText],
					delegate: BufferDropTarget(
						target: .intoView(view), app: app, workspace: workspace, isTargeted: nil))
		}
		.frame(minWidth: 240, maxWidth: .infinity, maxHeight: .infinity)
	}
}

/// The tab bar above one view (VIEW-TAB-1): the tabs in order, the active one marked, and the
/// `active` buffer's title shown with Notepad++'s asterisk while it is dirty.
private struct TabBar: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	let view: EditorViewID

	var body: some View {
		let tabs = workspace.tabs(view)
		let isActiveView = workspace.activeView == view && workspace.isVisible(view)
		HStack(spacing: 0) {
			ScrollView(.horizontal, showsIndicators: false) {
				HStack(spacing: 1) {
					ForEach(Array(tabs.buffers.enumerated()), id: \.element) { index, id in
						if let buffer = workspace.store.buffer(id: id) {
							TabItem(
								title: buffer.isDirty ? "*\(buffer.name)" : buffer.name,
								isReadOnly: buffer.isReadOnly,
								isActive: tabs.activeIndex == index && isActiveView,
								help: buffer.fileURL?.path ?? buffer.name,
								onActivate: {
									Task { await workspace.activate(id, in: view) }
								},
								onClose: {
									Task { await workspace.close(id, in: view) }
								})
								.contextMenu {
									TabContextMenu(
										workspace: workspace, view: view, id: id,
										index: index, count: tabs.buffers.count)
								}
								.onDrag {
									NSItemProvider(
										object: DragPayload(view: view, id: id).encoded as NSString)
								}
								.onDrop(
									of: [.plainText],
									delegate: BufferDropTarget(
										target: .tab(view, index), app: app, workspace: workspace,
										isTargeted: nil))
						}
					}
				}
				.padding(.trailing, 12)
			}
			Spacer(minLength: 0)
		}
		.frame(height: 27)
		.background(isActiveView ? Color(nsColor: .controlBackgroundColor) : Color(nsColor: .windowBackgroundColor))
		.accessibilityLabel("\(view == .main ? "Main" : "Sub") view tabs")
	}
}

private struct TabItem: View {
	let title: String
	let isReadOnly: Bool
	let isActive: Bool
	let help: String
	let onActivate: () -> Void
	let onClose: () -> Void

	var body: some View {
		HStack(spacing: 5) {
			Text(title)
				.font(.system(size: 11))
				.lineLimit(1)
				.truncationMode(.middle)
			if isReadOnly {
				Image(systemName: "lock.fill")
					.font(.system(size: 8))
					.foregroundStyle(.secondary)
					.accessibilityLabel("read-only")
			}
			Button(action: onClose) {
				Image(systemName: "xmark")
					.font(.system(size: 8, weight: .bold))
					.foregroundStyle(.secondary)
			}
			.buttonStyle(.plain)
			.help("Close")
			.accessibilityLabel("Close \(title)")
		}
		.padding(.horizontal, 8)
		.frame(height: 25)
		.background(
			isActive
				? Color(nsColor: .textBackgroundColor)
				: Color(nsColor: .windowBackgroundColor))
		.overlay(alignment: .bottom) {
			if isActive {
				Rectangle()
					.fill(Color.accentColor)
					.frame(height: 2)
			}
		}
		.contentShape(Rectangle())
		.onTapGesture(perform: onActivate)
		.help(help)
	}
}

/// The tab context menu: Close, Close All But This, Move to Other View, Clone to Other View and
/// Close All to the Left / Right (`IDM_FILE_CLOSEALL*`, menuCmdID.h:26-50).
private struct TabContextMenu: View {
	let workspace: Workspace
	let view: EditorViewID
	let id: Buffer.ID
	let index: Int
	let count: Int

	var body: some View {
		Button("Close") {
			Task { await workspace.close(id, in: view) }
		}
		Button("Close All But This") {
			// The clicked tab, not the active one (`fileCloseAllButCurrent` acts on the buffer the
			// command was given).
			Task { await workspace.closeAllBut(id, in: view) }
		}
		Button("Move to Other View") {
			Task { await workspace.moveOrClone(id, from: view, clone: false) }
		}
		Button("Clone to Other View") {
			Task { await workspace.moveOrClone(id, from: view, clone: true) }
		}
		Divider()
		Button("Close All to the Left") {
			Task { await workspace.closeAll(in: view, onSide: .left, of: id) }
		}
		.disabled(index == 0)
		Button("Close All to the Right") {
			Task { await workspace.closeAll(in: view, onSide: .right, of: id) }
		}
		.disabled(index == count - 1)
	}
}

/// Notepad++'s status bar text: end-of-line format, encoding, caret/selection and document size
/// (Notepad_plus.cpp:3258-3329 and 4592-4700), for the active view.
struct StatusBar: View {
	let status: StatusLine
	let isReadOnly: Bool

	var body: some View {
		HStack(spacing: 14) {
			Text(status.position)
			Spacer(minLength: 12)
			Text(status.size)
			Text(status.eol)
			Text(status.encoding)
			if isReadOnly {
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

/// Gives the window its title, turns macOS window tabbing off, and sends a close attempt to the quit
/// check that Notepad++ runs when its window is closed (VIEW-WIN-1).
///
/// The close button is the hook, not the window delegate: SwiftUI's window controller is the
/// delegate, and taking that role away leaves the scene without a window whenever the app is
/// launched by opening a file.
private struct WindowConfigurator: NSViewRepresentable {
	let app: AppModel

	final class Coordinator {
		var isConfigured = false
		let closeHandler = CloseHandler()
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
		nsView.window?.title = app.title
	}

	private func configure(_ window: NSWindow, coordinator: Coordinator) {
		guard !coordinator.isConfigured else { return }
		coordinator.isConfigured = true
		// The tabs are Notepad++'s two tab bars, not macOS window tabs.
		window.tabbingMode = .disallowed
		// Tessera restores its own workspace (M2b), never AppKit's copy of this window.
		window.isRestorable = false
		window.title = app.title
		window.identifier = NSUserInterfaceItemIdentifier("tessera-workspace")
		// Closing the workspace window quits, as closing Notepad++'s window exits it.
		if let closeButton = window.standardWindowButton(.closeButton) {
			closeButton.target = coordinator.closeHandler
			closeButton.action = #selector(CloseHandler.closeWorkspace(_:))
		}
	}
}

/// Runs the quit sequence when the window's close button is pressed: `NSApp.terminate` asks
/// `applicationShouldTerminate`, which puts the *Save* question to every dirty buffer, and a
/// cancelled answer leaves the app and its window running.
@MainActor
private final class CloseHandler: NSObject {
	@objc func closeWorkspace(_ sender: Any?) {
		NSApp.terminate(nil)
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

// MARK: - Drag and drop

/// What a dragged tab carries: which view it came from and which buffer it is.
private struct DragPayload {
	let view: EditorViewID
	let id: Buffer.ID

	var encoded: String { "tessera-tab:\(view.rawValue):\(id)" }

	init(view: EditorViewID, id: Buffer.ID) {
		self.view = view
		self.id = id
	}

	init?(_ text: String) {
		let parts = text.split(separator: ":")
		guard parts.count == 3, parts[0] == "tessera-tab",
			let raw = Int(parts[1]), let view = EditorViewID(rawValue: raw), let id = Int(parts[2])
		else {
			return nil
		}
		self.view = view
		self.id = id
	}
}

/// Where a dragged tab is dropped: onto one tab of a view (reorder, or move/clone when it comes from
/// the other view) or into a view's editor area (move/clone to the end).
private struct BufferDropTarget: DropDelegate {
	enum Target {
		case tab(EditorViewID, Int)
		case intoView(EditorViewID)
	}

	let target: Target
	let app: AppModel
	let workspace: Workspace
	var isTargeted: Binding<Bool>?

	func dropEntered(info: DropInfo) {
		isTargeted?.wrappedValue = true
	}

	func dropExited(info: DropInfo) {
		isTargeted?.wrappedValue = false
	}

	func performDrop(info: DropInfo) -> Bool {
		isTargeted?.wrappedValue = false
		guard let provider = info.itemProviders(for: [.plainText]).first else { return false }

		// Dropping with ⌥ clones instead of moving, as Ctrl does in Notepad++ (NppNotification.cpp:797).
		let clones = NSEvent.modifierFlags.contains(.option)

		Task { @MainActor in
			guard let payload = DragPayload(await Self.text(from: provider)) else { return }
			switch target {
			case let .tab(view, index):
				if payload.view == view {
					workspace.moveTab(payload.id, in: view, to: index)
				} else {
					await workspace.moveOrClone(payload.id, from: payload.view, clone: clones)
				}
			case let .intoView(view):
				if payload.view == view {
					workspace.moveTab(payload.id, in: view, to: workspace.tabs(view).buffers.count)
				} else {
					await workspace.moveOrClone(payload.id, from: payload.view, clone: clones)
				}
			}
			app.refresh()
		}
		return true
	}

	private static func text(from provider: NSItemProvider) async -> String {
		await withCheckedContinuation { continuation in
			provider.loadObject(ofClass: NSString.self) { object, _ in
				continuation.resume(returning: (object as? NSString).map(String.init) ?? "")
			}
		}
	}
}
