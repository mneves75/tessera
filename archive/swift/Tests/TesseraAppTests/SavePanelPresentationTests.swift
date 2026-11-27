import AppKit
import Foundation
import Testing

@testable import Tessera

/// X7 (docs/specs/fixes/spec.md): the system Save panel is a sheet on the workspace window when there
/// is one and application-modal only without one.
///
/// The system panel's logic is `AppPanels.systemSave(makePanel:)`; `AppPanels.system` passes
/// `NSSavePanel()`. These tests pass a recording panel instead, so nothing is ever shown, and an
/// offscreen window that is never ordered in. What they cannot pin: that `NSSavePanel`'s own
/// `beginSheetModal(for:completionHandler:)` shows a sheet, which needs a running app on screen.
@MainActor
struct SavePanelPresentationTests {
	init() {
		_ = NSApplication.shared
	}

	/// Records how it was presented and answers at once, without any UI.
	@MainActor
	final class RecordingPanel: SavePanelPresenting {
		var nameFieldStringValue = ""
		var canCreateDirectories = false
		var url: URL? = URL(fileURLWithPath: "/tmp/chosen.txt")
		var sheetHosts: [NSWindow] = []
		var modalRuns = 0
		let response: NSApplication.ModalResponse

		init(response: NSApplication.ModalResponse = .OK) {
			self.response = response
		}

		func runModal() -> NSApplication.ModalResponse {
			modalRuns += 1
			return response
		}

		func beginSheetModal(
			for window: NSWindow, completionHandler handler: @escaping (NSApplication.ModalResponse) -> Void
		) {
			sheetHosts.append(window)
			handler(response)
		}
	}

	/// The test owns the window; it is never ordered in, so it never becomes `promptWindow`.
	private func offscreenWindow() -> NSWindow {
		let window = NSWindow(
			contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
			backing: .buffered, defer: false)
		window.isReleasedWhenClosed = false
		return window
	}

	@Test func aWindowMeansASheetAndNoWindowMeansModal() {
		let window = offscreenWindow()
		defer { window.close() }
		#expect(PanelPresentation(window: window) == .sheet(window))
		#expect(PanelPresentation(window: nil) == .modal)
	}

	@Test func theSystemSavePanelIsASheetOnTheWindowItIsGiven() async {
		let window = offscreenWindow()
		defer { window.close() }
		let panel = RecordingPanel()
		let save = AppPanels.systemSave(makePanel: { panel })

		let url = await save("notes.txt", window)

		#expect(panel.sheetHosts.count == 1)
		#expect(panel.sheetHosts.first === window)
		#expect(panel.modalRuns == 0)
		#expect(panel.nameFieldStringValue == "notes.txt")
		#expect(panel.canCreateDirectories)
		#expect(url == panel.url)
	}

	@Test func theSystemSavePanelIsModalOnlyWithoutAWindow() async {
		let panel = RecordingPanel()
		let save = AppPanels.systemSave(makePanel: { panel })

		let url = await save("notes.txt", nil)

		#expect(panel.modalRuns == 1)
		#expect(panel.sheetHosts.isEmpty)
		#expect(url == panel.url)
	}

	@Test func aCancelledSheetReturnsNoURL() async {
		let window = offscreenWindow()
		defer { window.close() }
		let panel = RecordingPanel(response: .cancel)
		#expect(await AppPanels.systemSave(makePanel: { panel })("notes.txt", window) == nil)
		#expect(panel.sheetHosts.count == 1)
	}
}
