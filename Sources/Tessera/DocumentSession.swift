import AppKit
import EditorKit
import SwiftUI

/// Identifies one document window. A fresh value per Open/New, so every document gets its own
/// window; `WindowGroup(for:)` carries it as the scene value.
struct DocumentID: Codable, Hashable, Sendable {
	var uuid = UUID()

	/// The window identifier the app matches a session to.
	var identifierString: String { uuid.uuidString }
}

/// The status bar's four sections, formatted the way `Notepad_plus::updateStatusBar` and
/// `setDisplayFormat`/`setUniModeText` format them (Notepad_plus.cpp:3258-3329, 4592-4700).
struct StatusLine: Equatable {
	var eol = ""
	var encoding = ""
	var position = "Ln: 1    Col: 1    Pos: 1"
	var size = "length: 0    lines: 1"
}

/// One window's document: the buffer, its menu actions, and the status shown for it.
///
/// The text stays in Scintilla (through `Buffer`); this type holds window state only and is the
/// value the menu commands act on through `FocusedValue`.
@MainActor
final class DocumentSession: ObservableObject, Identifiable {
	let id: DocumentID
	private(set) var buffer: Buffer

	@Published private(set) var status = StatusLine()
	@Published private(set) var title = "Tessera"
	@Published private(set) var isReadOnly = false

	private let workspace: Workspace

	init(id: DocumentID, buffer: Buffer, workspace: Workspace) {
		self.id = id
		self.buffer = buffer
		self.workspace = workspace
		connect()
		refreshStatus()
	}

	/// Swaps in another buffer, used when Open fills the front window's empty untitled document.
	func adopt(_ newBuffer: Buffer) {
		buffer = newBuffer
		connect()
		refreshStatus()
	}

	private func connect() {
		buffer.onChange = { [weak self] in self?.refreshStatus() }
		buffer.onNotification = { [weak self] _ in self?.refreshStatus() }
	}

	// MARK: - File actions

	var canReplaceOnOpen: Bool { buffer.canBeReplacedByOpen }

	func save() {
		guard !buffer.needsSaveAs else {
			saveAs()
			return
		}
		perform { try buffer.save() }
		applyLanguage()
	}

	func saveAs() {
		let panel = NSSavePanel()
		panel.nameFieldStringValue = buffer.fileURL?.lastPathComponent ?? buffer.name
		panel.canCreateDirectories = true
		guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
		panel.beginSheetModal(for: window) { [weak self] response in
			guard response == .OK, let url = panel.url else { return }
			Task { @MainActor in
				self?.perform { try self?.buffer.save(to: url) }
				self?.applyLanguage()
			}
		}
	}

	/// Save a Copy As: writes the bytes and leaves the buffer on its own file.
	func saveCopyAs() {
		let panel = NSSavePanel()
		panel.nameFieldStringValue = buffer.fileURL?.lastPathComponent ?? buffer.name
		panel.canCreateDirectories = true
		guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
		panel.beginSheetModal(for: window) { [weak self] response in
			guard response == .OK, let url = panel.url else { return }
			Task { @MainActor in self?.perform { try self?.buffer.writeCopy(to: url) } }
		}
	}

	/// Open fills this window's empty untitled document: the old buffer leaves the workspace, so its
	/// number is free for the next New.
	func openReplacingUntitled(url: URL) throws {
		try buffer.adoptFile(at: url, options: workspace.loadOptions)
		refreshStatus()
		applyLanguage()
	}

	func reloadFromDisk() {
		perform { try buffer.reload(options: workspace.loadOptions) }
		applyLanguage()
	}

	/// Asks what to do with unsaved changes. Returns true when the caller may close the window.
	func confirmClose() -> Bool {
		guard buffer.isDirty else { return true }
		let alert = NSAlert()
		alert.messageText = "Do you want to save the changes to “\(buffer.name)”?"
		alert.informativeText = "Your changes will be lost if you don’t save them."
		alert.addButton(withTitle: "Save")
		alert.addButton(withTitle: "Don’t Save")
		alert.addButton(withTitle: "Cancel")
		switch alert.runModal() {
		case .alertFirstButtonReturn:
			save()
			return !buffer.isDirty
		case .alertSecondButtonReturn:
			return true
		default:
			return false
		}
	}

	/// Called once the window really closes, so the workspace stops counting the buffer.
	func windowDidClose() {
		workspace.close(buffer)
	}

	// MARK: - Encoding menu

	func encodeIn(_ mode: UniMode) {
		perform { try buffer.encode(in: mode, options: workspace.loadOptions) }
		applyLanguage()
	}

	func encodeIn(codePage: Int) {
		perform { try buffer.encode(inCodePage: codePage, options: workspace.loadOptions) }
		applyLanguage()
	}

	func convert(to mode: UniMode) {
		perform { try buffer.convert(to: mode, ansiCodePage: workspace.loadOptions.ansiCodePage) }
	}

	// MARK: - Edit menu

	func convertEOL(to eol: EOLType) {
		perform { buffer.convertEOL(to: eol) }
	}

	// MARK: - Language

	/// M1: the cpp lexer for C and C++ files, plain text for everything else, and no lexer at all in
	/// large-file mode (Buffer.cpp:2074-2081 only attaches one for a normal load).
	func applyLanguage() {
		let name = buffer.isLargeFile ? nil : LanguageCatalog.lexerName(forFileNamed: buffer.name)
		do {
			if let name {
				try buffer.editor.setLexer(name)
				if name == "cpp" {
					buffer.editor.setKeywords(LanguageCatalog.cppKeywords, forList: 0)
				}
			} else {
				try buffer.editor.setLexer("null")
			}
			buffer.editor.colourise()
		} catch {
			NSLog("Tessera: lexer unavailable: %@", String(describing: error))
		}
	}

	// MARK: - Status

	func refreshStatus() {
		let editor = buffer.editor
		let caret = editor.send(Sci.SCI_GETCURRENTPOS)
		let line = editor.send(Sci.SCI_LINEFROMPOSITION, wParam: caret) + 1
		let column = editor.send(Sci.SCI_GETCOLUMN, wParam: caret) + 1
		let length = editor.send(Sci.SCI_GETLENGTH)
		let lines = editor.send(Sci.SCI_GETLINECOUNT)

		let selectionStart = editor.send(Sci.SCI_GETSELECTIONSTART)
		let selectionEnd = editor.send(Sci.SCI_GETSELECTIONEND)
		let position: String
		if selectionStart == selectionEnd {
			position = "Ln: \(Self.commafy(line))    Col: \(Self.commafy(column))"
				+ "    Pos: \(Self.commafy(caret + 1))"
		} else {
			let characters = editor.send(
				Sci.SCI_COUNTCHARACTERS, wParam: selectionStart, lParam: selectionEnd)
			let selectedLines =
				editor.send(Sci.SCI_LINEFROMPOSITION, wParam: selectionEnd)
				- editor.send(Sci.SCI_LINEFROMPOSITION, wParam: selectionStart) + 1
			position = "Ln: \(Self.commafy(line))    Col: \(Self.commafy(column))"
				+ "    Sel: \(Self.commafy(characters)) | \(Self.commafy(selectedLines))"
		}

		status = StatusLine(
			eol: buffer.eol.displayName,
			encoding: buffer.encoding.displayName,
			position: position,
			size: "length: \(Self.commafy(length))    lines: \(Self.commafy(lines))")
		title = buffer.windowTitle
		isReadOnly = buffer.isReadOnly
	}

	/// `commafyInt` (Notepad_plus.cpp:4592): thousands separators, as Notepad++ shows counts.
	private static func commafy(_ value: Int) -> String {
		value.formatted(.number.grouping(.automatic))
	}

	// MARK: - Errors

	private func perform(_ action: () throws -> Void) {
		do {
			try action()
		} catch {
			NSAlert(error: error).runModal()
		}
		refreshStatus()
	}
}

// MARK: - Focused value

private struct DocumentSessionKey: FocusedValueKey {
	typealias Value = DocumentSession
}

extension FocusedValues {
	var documentSession: DocumentSession? {
		get { self[DocumentSessionKey.self] }
		set { self[DocumentSessionKey.self] = newValue }
	}
}
