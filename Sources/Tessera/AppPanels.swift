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
