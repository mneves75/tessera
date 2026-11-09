import AppKit
import EditorKit
import SwiftUI

/// File and Edit additions: New, Open, the save family, Reload from Disk, Close and EOL conversion.
/// Every entry acts on the focused window's document.
struct DocumentCommands: Commands {
	let app: AppModel
	@Environment(\.openWindow) private var openWindow
	@FocusedValue(\.documentSession) private var session

	var body: some Commands {
		CommandGroup(replacing: .newItem) {
			Button("New") { newDocument() }
				.keyboardShortcut("n", modifiers: .command)
			Button("Open…") { open() }
				.keyboardShortcut("o", modifiers: .command)
		}

		CommandGroup(replacing: .saveItem) {
			Button("Save") { Task { await session?.save() } }
				.keyboardShortcut("s", modifiers: .command)
				.disabled(session == nil)
			Button("Save As…") { Task { await session?.saveAs() } }
				.keyboardShortcut("s", modifiers: [.command, .shift])
				.disabled(session == nil)
			Button("Save a Copy As…") { session?.saveCopyAs() }
				.disabled(session == nil)
			Button("Reload from Disk") { Task { await session?.reloadFromDisk() } }
				.disabled(session == nil)
			Divider()
			Button("Close") { closeFocusedWindow() }
				.keyboardShortcut("w", modifiers: .command)
				.disabled(session == nil)
		}

		CommandGroup(after: .pasteboard) {
			Divider()
			// Notepad++ keeps EOL Conversion in the Edit menu (Notepad_plus.rc, "EOL Conversion").
			Menu("EOL Conversion") {
				ForEach(EOLType.allCases.filter { $0 != .unknown }, id: \.self) { eol in
					Button(eol.displayName) { session?.convertEOL(to: eol) }
				}
			}
			.disabled(session == nil)
		}
	}

	private func newDocument() {
		do {
			let id = try app.prepareNewDocument()
			openWindow(value: id)
		} catch {
			NSAlert(error: error).runModal()
		}
	}

	/// File > Open, and every other source: the routing is VIEW-OPEN-1, in `AppModel`.
	private func open() {
		let panel = NSOpenPanel()
		panel.allowsMultipleSelection = true
		panel.canChooseDirectories = false
		panel.canChooseFiles = true
		guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
		panel.beginSheetModal(for: window) { [app, openWindow, session] response in
			guard response == .OK else { return }
			let urls = panel.urls
			Task { @MainActor in
				await app.openFiles(urls: urls, front: session, open: openWindow)
			}
		}
	}

	private func closeFocusedWindow() {
		guard let session, let window = app.window(for: session) else { return }
		// ⌘W goes through the same path as the close button: the window delegate asks about unsaved
		// changes, so there is exactly one prompt.
		window.performClose(nil)
	}
}

/// The Encoding menu: Notepad++'s "Encode in" modes, the Character sets submenu with the 46 code
/// pages in their 16 groups, and the "Convert to" entries (Notepad_plus.rc:871-1000).
///
/// *Encode in ANSI* and *Convert to ANSI* are disabled: in the UTF-8 system code page mode there is
/// no ANSI document to produce (ENC-SYS-1, Notepad_plus.cpp:726-731). A code page this build cannot
/// convert through is disabled too (ENC-CP-1).
struct EncodingCommands: Commands {
	@FocusedValue(\.documentSession) private var session

	var body: some Commands {
		CommandMenu("Encoding") {
			Button("Encode in ANSI") {}
				.disabled(true)
			Button("Encode in UTF-8") { session?.encodeIn(.utf8NoBOM) }
			Button("Encode in UTF-8-BOM") { session?.encodeIn(.utf8) }
			Button("Encode in UTF-16 BE BOM") { session?.encodeIn(.utf16BE) }
			Button("Encode in UTF-16 LE BOM") { session?.encodeIn(.utf16LE) }

			Divider()

			Menu("Character sets") {
				ForEach(EncodingCatalog.groups) { group in
					Menu(group.name) {
						ForEach(group.entries) { entry in
							Button(entry.label) { session?.encodeIn(codePage: entry.codePage) }
								.disabled(!EncodingCatalog.isSupported(codePage: entry.codePage))
						}
					}
				}
			}

			Divider()

			Button("Convert to ANSI") {}
				.disabled(true)
			Button("Convert to UTF-8") { session?.convert(to: .utf8NoBOM) }
			Button("Convert to UTF-8-BOM") { session?.convert(to: .utf8) }
			Button("Convert to UTF-16 BE BOM") { session?.convert(to: .utf16BE) }
			Button("Convert to UTF-16 LE BOM") { session?.convert(to: .utf16LE) }
		}
	}
}
