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
		save: { suggestedName, window in
			let panel = NSSavePanel()
			panel.nameFieldStringValue = suggestedName
			panel.canCreateDirectories = true
			guard let window else {
				return panel.runModal() == .OK ? panel.url : nil
			}
			let response = await withCheckedContinuation { continuation in
				panel.beginSheetModal(for: window) { continuation.resume(returning: $0) }
			}
			return response == .OK ? panel.url : nil
		})
}
