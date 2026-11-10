import AppKit
import EditorKit
import SwiftUI

/// File and View commands, and the save family, for the workspace window.
///
/// Every entry acts on the workspace's active view, which is what makes the menus work with two
/// views and one window (VIEW-WIN-1, VIEW-TAB-1, VIEW-CLOSE-1).
struct WorkspaceCommands: Commands {
	@ObservedObject var app: AppModel

	var body: some Commands {
		CommandGroup(replacing: .newItem) {
			Button("New") { newDocument() }
				.keyboardShortcut("n", modifiers: .command)
			Button("Open…") { open() }
				.keyboardShortcut("o", modifiers: .command)
		}

		CommandGroup(replacing: .saveItem) {
			Button("Save") { Task { await app.saveActive() } }
				.keyboardShortcut("s", modifiers: .command)
				.disabled(!hasActiveBuffer)
			Button("Save As…") { Task { await app.saveAsActive() } }
				.keyboardShortcut("s", modifiers: [.command, .shift])
				.disabled(!hasActiveBuffer)
			Button("Save a Copy As…") { app.saveCopyAsActive() }
				.disabled(!hasActiveBuffer)
			Button("Save All") { Task { await app.workspace?.saveAll() } }
				.disabled(!hasBuffers)
			Button("Reload from Disk") { Task { await app.reloadActiveFromDisk() } }
				.disabled(!hasActiveBuffer)
			Divider()
			Button("Close") { Task { await app.workspace?.closeActive() } }
				.keyboardShortcut("w", modifiers: .command)
				.disabled(!hasActiveBuffer)
			Button("Close All") { Task { await app.workspace?.closeAll() } }
				.disabled(!hasBuffers)
			Button("Close All But Current") { Task { await app.workspace?.closeAllButCurrent() } }
				.disabled(!hasActiveBuffer)
		}

		CommandMenu("View") {
			Button("Move to Other View") {
				Task { await app.workspace?.moveActiveToOtherView() }
			}
			.disabled(!(app.workspace?.canMoveToOtherView ?? false))
			Button("Clone to Other View") {
				Task { await app.workspace?.cloneActiveToOtherView() }
			}
			.disabled(!hasActiveBuffer)
			Divider()
			Button("Next Tab") { Task { await app.workspace?.activateNextTab() } }
				.keyboardShortcut(.tab, modifiers: .control)
				.disabled(!hasActiveBuffer)
			Button("Previous Tab") { Task { await app.workspace?.activatePreviousTab() } }
				.keyboardShortcut(.tab, modifiers: [.control, .shift])
				.disabled(!hasActiveBuffer)
		}

		CommandGroup(after: .pasteboard) {
			Divider()
			// Notepad++ keeps EOL Conversion in the Edit menu (Notepad_plus.rc, "EOL Conversion").
			Menu("EOL Conversion") {
				ForEach(EOLType.allCases.filter { $0 != .unknown }, id: \.self) { eol in
					Button(eol.displayName) { app.convertActiveEOL(to: eol) }
				}
			}
			.disabled(!hasActiveBuffer)
		}
	}

	private var hasActiveBuffer: Bool { app.workspace?.activeBuffer != nil }

	private var hasBuffers: Bool { !(app.workspace?.store.buffers.isEmpty ?? true) }

	private func newDocument() {
		Task {
			do {
				_ = try await app.workspace?.newDocument()
			} catch {
				NSAlert(error: error).runModal()
			}
		}
	}

	/// File > Open: the panel's files go through the same routing as the Dock, the Finder and the
	/// command line (VIEW-OPEN-1).
	private func open() {
		let panel = NSOpenPanel()
		panel.allowsMultipleSelection = true
		panel.canChooseDirectories = false
		panel.canChooseFiles = true
		guard let window = app.promptWindow else { return }
		panel.beginSheetModal(for: window) { response in
			guard response == .OK else { return }
			let urls = panel.urls
			Task { @MainActor in
				for url in urls {
					await app.workspace?.open(url: url)
				}
				app.refresh()
			}
		}
	}
}

/// The Encoding menu: Notepad++'s "Encode in" modes, the Character sets submenu with the 46 code
/// pages in their 16 groups, and the "Convert to" entries (Notepad_plus.rc:871-1000).
///
/// *Encode in ANSI* and *Convert to ANSI* are disabled: in the UTF-8 system code page mode there is
/// no ANSI document to produce (ENC-SYS-1, Notepad_plus.cpp:726-731). Every one of the 46 code pages
/// converts (ENC-CP-1), so none of the Character sets items is disabled.
struct EncodingCommands: Commands {
	@ObservedObject var app: AppModel

	var body: some Commands {
		CommandMenu("Encoding") {
			Button("Encode in ANSI") {}
				.disabled(true)
			Button("Encode in UTF-8") { app.encodeActive(in: .utf8NoBOM) }
			Button("Encode in UTF-8-BOM") { app.encodeActive(in: .utf8) }
			Button("Encode in UTF-16 BE BOM") { app.encodeActive(in: .utf16BE) }
			Button("Encode in UTF-16 LE BOM") { app.encodeActive(in: .utf16LE) }

			Divider()

			Menu("Character sets") {
				ForEach(EncodingCatalog.groups) { group in
					Menu(group.name) {
						ForEach(group.entries) { entry in
							Button(entry.label) { app.encodeActive(inCodePage: entry.codePage) }
						}
					}
				}
			}

			Divider()

			Button("Convert to ANSI") {}
				.disabled(true)
			Button("Convert to UTF-8") { app.convertActive(to: .utf8NoBOM) }
			Button("Convert to UTF-8-BOM") { app.convertActive(to: .utf8) }
			Button("Convert to UTF-16 BE BOM") { app.convertActive(to: .utf16BE) }
			Button("Convert to UTF-16 LE BOM") { app.convertActive(to: .utf16LE) }
		}
	}
}
