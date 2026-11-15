import AppKit

/// The panels File > Open and Save As show.
///
/// They are the app's, not the workspace's, and they are answers the user gives like any question,
/// so they are here behind two closures: the app shows AppKit panels, and a test answers them without
/// a window. Every command that shows one holds the workspace's prompt gate meanwhile, so a panel is
/// as exclusive as a close question.
@MainActor
struct AppPanels {
	/// The files the Open panel returned, or none when it was cancelled.
	var open: @MainActor (NSWindow?) async -> [URL]
	/// The URL the Save As panel returned, or nil when it was cancelled. It is a sheet on the window
	/// when there is one, like every other prompt, and an application-modal panel only without one.
	var save: @MainActor (String, NSWindow?) async -> URL?

	static let system = AppPanels(
		open: { window in
			guard let window else { return [] }
			let panel = NSOpenPanel()
			panel.allowsMultipleSelection = true
			panel.canChooseDirectories = false
			panel.canChooseFiles = true
			await SheetHost.waitUntilFree(window)
			let response = await withCheckedContinuation { continuation in
				panel.beginSheetModal(for: window) { continuation.resume(returning: $0) }
			}
			return response == .OK ? panel.urls : []
		},
		save: systemSave(makePanel: { NSSavePanel() }))

	/// The system Save As panel over any panel that presents like `NSSavePanel`, so a test can hand it
	/// a recording panel and an offscreen window and see which presentation was chosen.
	static func systemSave(makePanel: @escaping @MainActor () -> any SavePanelPresenting)
		-> @MainActor (String, NSWindow?) async -> URL?
	{
		{ suggestedName, window in
			let panel = makePanel()
			panel.nameFieldStringValue = suggestedName
			panel.canCreateDirectories = true
			let response: NSApplication.ModalResponse
			switch PanelPresentation(window: window) {
			case .sheet(let host):
				await SheetHost.waitUntilFree(host)
				response = await withCheckedContinuation { continuation in
					panel.beginSheetModal(for: host) { continuation.resume(returning: $0) }
				}
			case .modal:
				response = panel.runModal()
			}
			return response == .OK ? panel.url : nil
		}
	}
}

/// Where and when a prompt's sheet is shown (VIEW-EXT-1, macOS-only rules).
@MainActor
enum SheetHost {
	static let workspaceWindowID = NSUserInterfaceItemIdentifier("tessera-workspace")

	/// The visible workspace window; without one, the top-level window under the key window's chain
	/// of sheets. A sheet hosted on another sheet (an error alert) or on another window (the About
	/// panel) was destroyed with it, without an answer, and the prompt gate stayed held.
	static func choose(windows: [NSWindow], key: NSWindow?, main: NSWindow?) -> NSWindow? {
		if let workspace = windows.first(where: { $0.identifier == workspaceWindowID && $0.isVisible }) {
			return workspace
		}
		guard var host = key ?? main ?? windows.first(where: { $0.isVisible }) else { return nil }
		while let parent = host.sheetParent {
			host = parent
		}
		return host
	}

	/// Returns once `window` shows no sheet. AppKit queues an alert begun on a window that already
	/// shows one, but an Open or Save panel begun so never appears and never calls back, which would
	/// hold the gate for good; so no prompt relies on the queue.
	static func waitUntilFree(_ window: NSWindow) async {
		await waitUntilFree { window.attachedSheet != nil }
	}

	/// The pause ignores cancellation: `Task.sleep` returns at once in a cancelled task, which would
	/// turn this loop into a busy one while a sheet stays up.
	static func waitUntilFree(_ hasSheet: () -> Bool) async {
		while hasSheet() {
			await withCheckedContinuation { continuation in
				DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(50)) {
					continuation.resume()
				}
			}
		}
	}
}

/// How a panel is shown: a sheet on the workspace window when there is one, like every other prompt,
/// and application-modal only without one (X7).
enum PanelPresentation: Equatable {
	case sheet(NSWindow)
	case modal

	init(window: NSWindow?) {
		self = window.map { .sheet($0) } ?? .modal
	}
}

/// The part of `NSSavePanel` the Save As panel uses.
@MainActor
protocol SavePanelPresenting: AnyObject {
	var nameFieldStringValue: String { get set }
	var canCreateDirectories: Bool { get set }
	var url: URL? { get }
	func runModal() -> NSApplication.ModalResponse
	func beginSheetModal(
		for window: NSWindow, completionHandler handler: @escaping (NSApplication.ModalResponse) -> Void)
}

extension NSSavePanel: SavePanelPresenting {}
