import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// The answers a test gives to the workspace's questions, and a record of what it was asked.
///
/// Every prompt in the rules goes through `WorkspaceDecisions`, so a test proves both what the rule
/// decided and whether it asked at all.
@MainActor
final class TestDecisions {
	var saveBeforeCloseAnswer: SaveDecision = .discard
	var saveBeforeCloseManyAnswer: SaveManyDecision = .discard
	var saveSucceeds = true
	/// When true, the save decision really writes the buffer (`Buffer.save()`), so a test can check
	/// that a *Yes* on close left the file saved and the buffer clean.
	var savesForReal = false
	var reloadAnswer = false
	var keepAnswer = true
	var createAnswer = true

	/// Runs while a question is still open, before its answer is returned: how a test closes a
	/// buffer under a question that is waiting for an answer, or tries a command that must not run.
	var whileAsking: (() async -> Void)?

	var saveBeforeCloseCalls: [Buffer] = []
	var saveBeforeCloseManyCalls: [(buffer: Buffer, isMulti: Bool)] = []
	var saveCalls: [Buffer] = []
	var reloadCalls: [Buffer] = []
	var keepCalls: [Buffer] = []
	var createCalls: [URL] = []
	var errors: [Error] = []

	var decisions: WorkspaceDecisions {
		WorkspaceDecisions(
			saveBeforeClose: { buffer in
				await self.whileAsking?()
				self.saveBeforeCloseCalls.append(buffer)
				return self.saveBeforeCloseAnswer
			},
			saveBeforeCloseMany: { buffer, isMulti in
				await self.whileAsking?()
				self.saveBeforeCloseManyCalls.append((buffer: buffer, isMulti: isMulti))
				return self.saveBeforeCloseManyAnswer
			},
			save: { buffer in
				self.saveCalls.append(buffer)
				if self.savesForReal {
					try buffer.save()
				}
				return self.saveSucceeds
			},
			reloadModified: { buffer in
				await self.whileAsking?()
				self.reloadCalls.append(buffer)
				return self.reloadAnswer
			},
			keepDeletedFile: { buffer in
				await self.whileAsking?()
				self.keepCalls.append(buffer)
				return self.keepAnswer
			},
			createMissingFile: { url in
				await self.whileAsking?()
				self.createCalls.append(url)
				return self.createAnswer
			},
			reportError: { error in
				self.errors.append(error)
			})
	}
}

@MainActor
enum TestSupport {
	/// A temporary folder for one test, removed by the caller's `defer`.
	static func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	@discardableResult
	static func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}

	/// The repository's pristine copies of Notepad++'s three model files, so every test gets real
	/// languages and styles (ADR 0009).
	static let modelsDirectory = URL(fileURLWithPath: #filePath)
		.deletingLastPathComponent()  // EditorKitTests
		.deletingLastPathComponent()  // Tests
		.deletingLastPathComponent()  // repository root
		.appendingPathComponent("Sources/NppCore/upstream/models", isDirectory: true)

	static func workspace(_ decisions: TestDecisions = TestDecisions()) throws -> Workspace {
		try #require(Workspace(decisions: decisions.decisions, modelsDirectory: modelsDirectory))
	}

	/// The number of entries in an item's extended ACL; macOS reports an item with none as ENOENT.
	static func aclEntryCount(atPath path: String) throws -> Int {
		guard let acl = acl_get_link_np(path, ACL_TYPE_EXTENDED) else {
			let error = errno
			guard error == ENOENT else { throw POSIXError(POSIXErrorCode(rawValue: error) ?? .EIO) }
			return 0
		}
		defer { acl_free(UnsafeMutableRawPointer(acl)) }
		var entry: acl_entry_t?
		var count = 0
		var result = acl_get_entry(acl, ACL_FIRST_ENTRY.rawValue, &entry)
		while result == 0 {
			count += 1
			result = acl_get_entry(acl, ACL_NEXT_ENTRY.rawValue, &entry)
		}
		return count
	}

	/// Adds an ACL entry to `url` with `chmod +a`, the way a user or an administrator would.
	static func addACL(_ entry: String, to url: URL) throws {
		let chmod = Process()
		chmod.executableURL = URL(fileURLWithPath: "/bin/chmod")
		chmod.arguments = ["+a", entry, url.path]
		try chmod.run()
		chmod.waitUntilExit()
		try #require(chmod.terminationStatus == 0)
	}
}

/// One session test's own world: a temporary root (removed when the fixture goes), its settings
/// directory, a workspace, the decisions it records and the controller built over them. Nothing here
/// reads or writes the real `~/Library/Application Support/Tessera/`.
@MainActor
final class SessionFixture {
	let root: URL
	let directory: SettingsDirectory
	let workspace: Workspace
	let decisions: TestDecisions

	init() throws {
		root = try TestSupport.temporaryDirectory()
		directory = SettingsDirectory(url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		decisions = TestDecisions()
		workspace = try TestSupport.workspace(decisions)
	}

	deinit {
		try? FileManager.default.removeItem(at: root)
	}

	func controller(
		settings: SessionSettings = SessionSettings(),
		operations: SessionFileOperations = .system
	) -> SessionController {
		let controller = SessionController(
			directory: directory, settings: settings, operations: operations)
		try? controller.prepareDirectories()
		return controller
	}

	/// Writes `path` under the fixture's root, creating its folders, and opens it.
	func open(
		_ path: String, contents: Data = Data("one\ntwo\nthree\n".utf8), codePage: Int? = nil
	) async throws -> Buffer {
		let url = root.appendingPathComponent(path)
		try FileManager.default.createDirectory(
			at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
		try contents.write(to: url)
		let options = NPCLoadOptions()
		if let codePage {
			options.forcedCodePage = codePage
		}
		let opened = await workspace.open(url: url, options: options)
		return try #require(opened)
	}

	/// Edits the buffer's own document, whichever view shows it (or the store's scratch view).
	func edit(_ buffer: Buffer, _ text: String) throws {
		try buffer.editor.setText(Data(text.utf8))
	}

	/// A second launch over the same settings root: a fresh workspace and controller, as the app has
	/// after it is started again.
	func relaunch() throws -> (
		workspace: Workspace, decisions: TestDecisions, controller: SessionController
	) {
		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let controller = SessionController(directory: directory)
		try controller.prepareDirectories()
		return (workspace, decisions, controller)
	}

	/// The payload file names in the backup folder, sorted.
	func payloads() -> [String] {
		((try? FileManager.default.contentsOfDirectory(atPath: directory.backupDirectory.path)) ?? [])
			.sorted()
	}
}

/// The `session.xml` fragments the session tests write by hand, in Notepad++'s attribute order and
/// with its four-space indentation (Parameters.cpp:4868-4911, NppXml.h:47-48).
enum SessionXML {
	/// A session with one `<File>` per entry, all in the main view.
	static func session(_ entries: [String], activeView: Int = 0) -> String {
		"""
		<?xml version="1.0" encoding="UTF-8"?>
		<NotepadPlus>
		    <Session activeView="\(activeView)">
		        <mainView activeIndex="0">
		\(entries.joined(separator: "\n"))
		        </mainView>
		        <subView activeIndex="0" />
		    </Session>
		</NotepadPlus>

		"""
	}

	/// One `<File>` element with every attribute Notepad++ writes for a plain buffer.
	static func file(
		_ path: String, payload: String = "", renamed: Bool = false, extra: String = "",
		children: String = ""
	) -> String {
		let renamedAttribute = renamed ? #" untitleTabRenamed="yes""# : ""
		return """
		            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(path)" backupFilePath="\(payload)" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no"\(renamedAttribute) mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no"\(extra)>\(children)</File>
		"""
	}

	static func write(_ text: String, to url: URL) throws {
		try Data(text.utf8).write(to: url)
	}
}
