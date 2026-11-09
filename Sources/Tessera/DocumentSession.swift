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

	/// Save. A read-only buffer, or a save the file system refused, routes to Save As.
	@discardableResult
	func save() async -> Bool {
		guard !buffer.needsSaveAs else {
			return await saveAs()
		}
		do {
			try buffer.save()
			applyLanguage()
			refreshStatus()
			return true
		} catch let failure as DocumentIOError {
			switch failure {
			case .directoryNotWritable, .notEnoughRoom, .notWritable:
				// ENC-SAVE-1: the original stays untouched and the buffer dirty; offer Save As.
				guard offerSaveAs(after: failure) else { return false }
				return await saveAs()
			default:
				present(failure)
				return false
			}
		} catch {
			present(error)
			return false
		}
	}

	@discardableResult
	func saveAs() async -> Bool {
		guard let url = runSavePanel(suggestedName: buffer.fileURL?.lastPathComponent ?? buffer.name)
		else {
			return false
		}
		do {
			try buffer.save(to: url)
			applyLanguage()
			refreshStatus()
			return true
		} catch {
			present(error)
			return false
		}
	}

	/// Save a Copy As: writes the bytes and leaves the buffer on its own file.
	func saveCopyAs() {
		guard let url = runSavePanel(suggestedName: buffer.fileURL?.lastPathComponent ?? buffer.name)
		else {
			return
		}
		do {
			try buffer.writeCopy(to: url)
		} catch {
			present(error)
		}
	}

	/// File > Reload from Disk (ENC-RELOAD-1).
	func reloadFromDisk() async {
		do {
			try await buffer.reloadFromDisk(options: workspace.loadOptions, prompts: prompts())
			applyLanguage()
			refreshStatus()
		} catch BufferError.untitledHasNoFile {
			// Nothing on disk to reload; Notepad++ does nothing for an untitled buffer.
		} catch {
			present(error)
		}
	}

	/// Asks what to do with unsaved changes. Returns true when the caller may close the window.
	func confirmClose() async -> Bool {
		guard buffer.isDirty else { return true }
		switch await askToSave(buffer) {
		case .cancel:
			return false
		case .discard:
			return true
		case .save:
			return await save()
		}
	}

	/// Called once the window really closes, so the workspace stops counting the buffer.
	func windowDidClose() {
		workspace.close(buffer)
	}

	/// Open fills this window's empty untitled document: the window keeps its identity and takes on
	/// the file (VIEW-OPEN-1 step 3).
	func openReplacingUntitled(url: URL) throws {
		try buffer.adoptFile(at: url, options: workspace.loadOptions)
		refreshStatus()
		applyLanguage()
	}

	// MARK: - Encoding menu

	func encodeIn(_ mode: UniMode) {
		performAsync { try await $0.buffer.encode(in: mode, options: $0.workspace.loadOptions, prompts: $0.prompts()) }
	}

	func encodeIn(codePage: Int) {
		performAsync { try await $0.buffer.encode(inCodePage: codePage, options: $0.workspace.loadOptions, prompts: $0.prompts()) }
	}

	func convert(to mode: UniMode) {
		perform { try buffer.convert(to: mode, ansiCodePage: workspace.loadOptions.defaultCodePage) }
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

	// MARK: - Prompts

	/// The interactive answers the encoding menu needs, as sheets on this document's window.
	func prompts() -> BufferPrompts {
		BufferPrompts(
			saveCurrentModification: { [weak self] in
				await self?.ask(
					message: "Save Current Modification",
					text: "You should save the current modification.\nAll the saved modifications cannot be undone.\n\nContinue?"
				) ?? false
			},
			loseUndoAbility: { [weak self] in
				await self?.ask(
					message: "Lose Undo Ability Warning",
					text: "You should save the current modification.\nAll the saved modifications cannot be undone.\n\nContinue?"
				) ?? false
			},
			reloadLosingChanges: { [weak self] in
				await self?.ask(
					message: "Reload",
					text: "Are you sure you want to reload the current file and lose the changes made in Tessera?"
				) ?? false
			},
			save: { [weak self] in
				guard let self else { return false }
				return await self.save()
			})
	}

	private func ask(message: String, text: String) async -> Bool {
		guard let window = window else { return false }
		let alert = NSAlert()
		alert.messageText = message
		alert.informativeText = text
		alert.addButton(withTitle: "Yes")
		alert.addButton(withTitle: "No")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				continuation.resume(returning: response == .alertFirstButtonReturn)
			}
		}
	}

	/// The Save / Don't Save / Cancel question, shared by closing a window and quitting.
	func askToSave(_ buffer: Buffer) async -> TerminationPlan.Answer {
		guard let window = window else { return .cancel }
		let alert = NSAlert()
		alert.messageText = "Save file “\(buffer.name)”?"
		alert.informativeText = "Your changes will be lost if you don't save them."
		alert.addButton(withTitle: "Save")
		alert.addButton(withTitle: "Don't Save")
		alert.addButton(withTitle: "Cancel")
		return await withCheckedContinuation { continuation in
			alert.beginSheetModal(for: window) { response in
				switch response {
				case .alertFirstButtonReturn: continuation.resume(returning: .save)
				case .alertSecondButtonReturn: continuation.resume(returning: .discard)
				default: continuation.resume(returning: .cancel)
				}
			}
		}
	}

	private func offerSaveAs(after failure: DocumentIOError) -> Bool {
		guard window != nil else { return false }
		let alert = NSAlert()
		alert.messageText = "The file could not be replaced."
		alert.informativeText = failure.errorDescription ?? ""
		alert.addButton(withTitle: "Save As…")
		alert.addButton(withTitle: "Cancel")
		return alert.runModal() == .alertFirstButtonReturn
	}

	private func runSavePanel(suggestedName: String) -> URL? {
		let panel = NSSavePanel()
		panel.nameFieldStringValue = suggestedName
		panel.canCreateDirectories = true
		return panel.runModal() == .OK ? panel.url : nil
	}

	/// This session's own window, so a prompt always has a sheet host even when the app is not the
	/// active one.
	private var window: NSWindow? {
		let identifier = id.identifierString
		return NSApp.windows.first { $0.identifier?.rawValue == identifier }
			?? NSApp.keyWindow ?? NSApp.mainWindow
	}

	private func present(_ error: Error) {
		NSAlert(error: error).runModal()
	}

	// MARK: - Actions

	private func perform(_ action: () throws -> Void) {
		do {
			try action()
		} catch {
			present(error)
		}
		refreshStatus()
	}

	private func performAsync(_ action: @escaping (DocumentSession) async throws -> Void) {
		Task { @MainActor in
			do {
				try await action(self)
			} catch {
				self.present(error)
			}
			self.applyLanguage()
			self.refreshStatus()
		}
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
