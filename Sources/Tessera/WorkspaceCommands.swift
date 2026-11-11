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
			Button("Open…") { Task { await app.openFromPanel() } }
				.keyboardShortcut("o", modifiers: .command)
		}

		CommandGroup(replacing: .saveItem) {
			Button("Save") { Task { await app.saveActive() } }
				.keyboardShortcut("s", modifiers: .command)
				.disabled(!hasActiveBuffer)
			Button("Save As…") { Task { await app.saveAsActive() } }
				.keyboardShortcut("s", modifiers: [.command, .shift])
				.disabled(!hasActiveBuffer)
			Button("Save a Copy As…") { Task { await app.saveCopyAsActive() } }
				.disabled(!hasActiveBuffer)
			// Notepad++ has Save All on Ctrl+Shift+S and Save As on Ctrl+Alt+S (Parameters.cpp:117-119);
			// macOS reserves ⇧⌘S for Save As, so Save All takes ⌥⌘S.
			Button("Save All") { Task { await app.workspace?.saveAll() } }
				.keyboardShortcut("s", modifiers: [.command, .option])
				.disabled(!hasBuffers)
			Button("Reload from Disk") { Task { await app.reloadActiveFromDisk() } }
				.keyboardShortcut("r", modifiers: .command)
				.disabled(!hasActiveBuffer)
			Divider()
			Button("Close") { Task { await app.workspace?.closeActive() } }
				.keyboardShortcut("w", modifiers: .command)
				.disabled(!hasActiveBuffer)
			Button("Close All") { Task { await app.workspace?.closeAll() } }
				.keyboardShortcut("w", modifiers: [.command, .shift])
				.disabled(!hasBuffers)
			Button("Close All But Current") { Task { await app.workspace?.closeAllButCurrent() } }
				.disabled(!hasActiveBuffer)
		}

		// The system View menu, above Enter Full Screen: one View menu, not a second one beside it.
		CommandGroup(before: .sidebar) {
			Button("Move to Other View") {
				Task { await app.workspace?.moveActiveToOtherView() }
			}
			.disabled(!(app.workspace?.canMoveToOtherView ?? false))
			Button("Clone to Other View") {
				Task { await app.workspace?.cloneActiveToOtherView() }
			}
			.disabled(!hasActiveBuffer)
			Button("Next Tab") { Task { await app.workspace?.activateNextTab() } }
				.keyboardShortcut(.tab, modifiers: .control)
				.disabled(!hasActiveBuffer)
			Button("Previous Tab") { Task { await app.workspace?.activatePreviousTab() } }
				.keyboardShortcut(.tab, modifiers: [.control, .shift])
				.disabled(!hasActiveBuffer)
			Divider()
		}

		CommandGroup(after: .pasteboard) {
			Divider()
			// Notepad++ keeps EOL Conversion in the Edit menu (Notepad_plus.rc, "EOL Conversion").
			Menu("EOL Conversion") {
				ForEach(EOLType.conversionChoices, id: \.self) { eol in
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
				app.present(error)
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
			ForEach(EncodingMenuEntry.encodeIn) { entry in
				Button(entry.title) { Task { await app.encodeActive(in: entry.mode) } }
			}

			Divider()

			Menu("Character sets") {
				ForEach(EncodingCatalog.groups) { group in
					Menu(group.name) {
						ForEach(group.entries) { entry in
							Button(entry.label) {
								Task { await app.encodeActive(inCodePage: entry.codePage) }
							}
						}
					}
				}
			}

			Divider()

			Button("Convert to ANSI") {}
				.disabled(true)
			ForEach(EncodingMenuEntry.convertTo) { entry in
				Button(entry.title) { app.convertActive(to: entry.mode) }
			}
		}
	}
}

/// The Encoding menu's enabled "Encode in" and "Convert to" entries, in menu order. The menu bar and
/// the status bar's encoding menu both list these, so the two cannot drift apart. The ANSI entries
/// are not here: they are disabled (ENC-SYS-1), and only the menu bar shows them.
struct EncodingMenuEntry: Identifiable {
	let title: String
	let mode: UniMode

	var id: String { title }

	static let encodeIn = [
		EncodingMenuEntry(title: "Encode in UTF-8", mode: .utf8NoBOM),
		EncodingMenuEntry(title: "Encode in UTF-8-BOM", mode: .utf8),
		EncodingMenuEntry(title: "Encode in UTF-16 BE BOM", mode: .utf16BE),
		EncodingMenuEntry(title: "Encode in UTF-16 LE BOM", mode: .utf16LE),
	]

	static let convertTo = [
		EncodingMenuEntry(title: "Convert to UTF-8", mode: .utf8NoBOM),
		EncodingMenuEntry(title: "Convert to UTF-8-BOM", mode: .utf8),
		EncodingMenuEntry(title: "Convert to UTF-16 BE BOM", mode: .utf16BE),
		EncodingMenuEntry(title: "Convert to UTF-16 LE BOM", mode: .utf16LE),
	]
}

extension EOLType {
	/// The formats Edit > EOL Conversion and the status bar's EOL menu offer.
	static let conversionChoices: [EOLType] = [.windows, .macintosh, .unix]
}
