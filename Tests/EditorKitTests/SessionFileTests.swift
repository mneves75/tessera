import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// What the app does with `session.xml` and the snapshot payloads: SES-WRITE-1, SES-READ-1,
/// VIEW-SNAP-1's three moments and VIEW-CLOSE-1 step 3.
///
/// Every test runs against a temporary settings root; nothing here reads or writes the real
/// `~/Library/Application Support/Tessera/`.
@MainActor
struct SessionFileTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Helpers

	@MainActor
	private struct Fixture {
		let root: URL
		let directory: SettingsDirectory
		let workspace: Workspace
		let decisions: TestDecisions
	}

	private func fixture() throws -> Fixture {
		let root = try TestSupport.temporaryDirectory()
		let directory = SettingsDirectory(url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		return Fixture(root: root, directory: directory, workspace: workspace, decisions: decisions)
	}

	private func controller(_ fixture: Fixture, settings: SessionSettings = SessionSettings()) -> SessionController {
		let controller = SessionController(directory: fixture.directory, settings: settings)
		try? controller.prepareDirectories()
		return controller
	}

	private func open(_ name: String, in fixture: Fixture, contents: Data? = nil, codePage: Int? = nil) async throws -> Buffer {
		let url = fixture.root.appendingPathComponent(name)
		let data = contents ?? Data("one\ntwo\nthree\n".utf8)
		try data.write(to: url)
		let options = NPCLoadOptions()
		options.defaultCodePage = 1252
		options.detectsEncoding = true
		if let codePage {
			options.forcedCodePage = codePage
		}
		let opened = await fixture.workspace.open(url: url, options: options)
		return try #require(opened)
	}

	/// Edits the buffer's own document, whichever view shows it (or the store's scratch view).
	private func edit(_ buffer: Buffer, _ text: String, in workspace: Workspace) throws {
		try buffer.editor.setText(Data(text.utf8))
	}

	private func contents(_ url: URL) -> Data? {
		try? Data(contentsOf: url)
	}

	private func payloads(_ directory: SettingsDirectory) -> [String] {
		let files = (try? FileManager.default.contentsOfDirectory(atPath: directory.backupDirectory.path)) ?? []
		return files.sorted()
	}

	// MARK: - Payload naming (Buffer.cpp:1309-1340)

	@Test func aPayloadIsNamedAfterTheFileAndTheLocalTime() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let store = SnapshotStore(directory: SettingsDirectory(url: root))
		let timeZone = try #require(TimeZone(identifier: "America/Sao_Paulo"))
		// 2024-03-01T15:34:56Z is 12:34:56 in São Paulo, which is the name Notepad++ writes: the
		// payload carries local time, as `localtime` and `wcsftime` do (Buffer.cpp:1330-1336).
		let date = Date(timeIntervalSince1970: 1_709_307_296)

		let url = store.payloadURL(forFileName: "a.cpp", at: date, timeZone: timeZone)
		#expect(url.lastPathComponent == "a.cpp@2024-03-01_123456")
		#expect(
			url.deletingLastPathComponent().standardizedFileURL
				== store.directory.backupDirectory.standardizedFileURL)
		// An untitled buffer's payload is named after its untitled name.
		#expect(store.payloadURL(forFileName: "new 4", at: date, timeZone: timeZone).lastPathComponent
			== "new 4@2024-03-01_123456")
	}

	// MARK: - Snapshot bytes (SES-SNAP-1, Buffer.cpp:1302-1384)

	@Test func aPayloadHoldsTheDocumentInTheBuffersOwnEncoding() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		// One moment, so every payload name is predictable.
		let date = Date(timeIntervalSince1970: 1_709_307_296)
		controller.snapshots.now = { date }

		let text = "café\n"
		// UTF-8 without BOM: the document's own bytes, copied as they are.
		let plain = try await open("plain.txt", in: fixture, contents: Data(text.utf8))
		try edit(plain, text, in: fixture.workspace)
		let plainResult = try controller.snapshot(plain, of: fixture.workspace)
		let plainPath = try #require(plainResult.url)
		#expect(contents(plainPath) == Data(text.utf8))

		// UTF-8 with BOM.
		let bom = try await open(
			"bom.txt", in: fixture, contents: Data([0xEF, 0xBB, 0xBF]) + Data(text.utf8))
		try edit(bom, text, in: fixture.workspace)
		let bomResult = try controller.snapshot(bom, of: fixture.workspace)
		let bomPath = try #require(bomResult.url)
		#expect(contents(bomPath) == Data([0xEF, 0xBB, 0xBF]) + Data(text.utf8))

		// UTF-16 little endian with BOM.
		var utf16 = Data([0xFF, 0xFE])
		for unit in text.utf16 {
			utf16.append(UInt8(unit & 0xFF))
			utf16.append(UInt8(unit >> 8))
		}
		let wide = try await open("wide.txt", in: fixture, contents: utf16)
		try edit(wide, text, in: fixture.workspace)
		let wideResult = try controller.snapshot(wide, of: fixture.workspace)
		let widePath = try #require(wideResult.url)
		#expect(contents(widePath) == utf16)

		// A 1252 buffer: UTF-8 without BOM written back in its code page (Buffer.cpp:1370-1384).
		let ansi = try await open("ansi.txt", in: fixture, contents: Data(text.utf8), codePage: 1252)
		try edit(ansi, text, in: fixture.workspace)
		let ansiResult = try controller.snapshot(ansi, of: fixture.workspace)
		let ansiPath = try #require(ansiResult.url)
		#expect(contents(ansiPath) == Data([0x63, 0x61, 0x66, 0xE9, 0x0A]))
	}

	// MARK: - The three moments (VIEW-SNAP-1)

	@Test func onlyTheActiveBufferIsSnapshottedOnTheTimerMoment() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let first = try await open("first.txt", in: fixture)
		let second = try await open("second.txt", in: fixture)
		try edit(first, "first edited\n", in: fixture.workspace)
		try edit(second, "second edited\n", in: fixture.workspace)
		try await fixture.workspace.activate(first.id, in: .main)
		#expect(fixture.workspace.activeBuffer === first)

		try controller.snapshotActiveBuffer(of: fixture.workspace)

		#expect(first.backupFilePath != nil)
		#expect(second.backupFilePath == nil)
		#expect(payloads(fixture.directory).count == 1)
	}

	@Test func switchingTabsSnapshotsTheOutgoingBuffer() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let first = try await open("first.txt", in: fixture)
		let second = try await open("second.txt", in: fixture)
		try edit(first, "first edited\n", in: fixture.workspace)
		try edit(second, "second edited\n", in: fixture.workspace)
		try await fixture.workspace.activate(first.id, in: .main)

		// Activating the other tab snapshots the one being left (Notepad_plus.cpp:5265-5270). The
		// buffer left on the way in was snapshotted then, and is not written again.
		let secondPayload = try #require(second.backupFilePath)
		#expect(first.backupFilePath == nil)
		await fixture.workspace.activate(second.id, in: .main)

		#expect(first.backupFilePath != nil)
		#expect(second.backupFilePath == secondPayload)
		#expect(payloads(fixture.directory).count == 2)
	}

	@Test func anUnchangedDirtyBufferIsNotWrittenAgain() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n", in: fixture.workspace)
		let firstResult = try controller.snapshot(buffer, of: fixture.workspace)
		let first = try #require(firstResult.url)
		let firstWrite = try FileManager.default.attributesOfItem(atPath: first.path)[.modificationDate] as? Date

		// Dirty but unchanged since the last snapshot: nothing is written (Buffer.cpp:1409-1413).
		let again = try controller.snapshot(buffer, of: fixture.workspace)
		#expect(again.url == nil)
		let secondWrite = try FileManager.default.attributesOfItem(atPath: first.path)[.modificationDate] as? Date
		#expect(firstWrite == secondWrite)

		// One more edit writes the same payload again.
		try edit(buffer, "edited twice\n", in: fixture.workspace)
		let thirdResult = try controller.snapshot(buffer, of: fixture.workspace)
		let third = try #require(thirdResult.url)
		#expect(third == first)
		#expect(contents(first) == Data("edited twice\n".utf8))
	}

	@Test func savingABufferDeletesItsPayloadAtTheNextSnapshotMoment() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n", in: fixture.workspace)
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)
		#expect(FileManager.default.fileExists(atPath: payload.path))

		// Saving makes it clean; the next snapshot moment deletes the payload and rewrites the
		// session (Buffer.cpp:1414-1432).
		try buffer.save()
		let deleted = try controller.snapshot(buffer, of: fixture.workspace)
		#expect(deleted.deletedPayload == payload.path)
		#expect(!FileManager.default.fileExists(atPath: payload.path))
		#expect(buffer.backupFilePath == nil)
		let stored = try controller.session.read()
		let session = try #require(stored)
		#expect(session.mainViewFiles.first?.backupFilePath == "")
	}

	@Test func aLargeFileIsNeverSnapshotted() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		buffer.markLargeFileForTesting()
		try edit(buffer, "edited\n", in: fixture.workspace)
		let result = try controller.snapshot(buffer, of: fixture.workspace)
		#expect(result.url == nil)
		#expect(payloads(fixture.directory).isEmpty)
	}

	@Test func aSnapshotRewritesSessionXMLSoACrashStillFindsThePayload() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n", in: fixture.workspace)
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)

		let stored = try controller.session.read()
		let session = try #require(stored)
		let entry = try #require(session.mainViewFiles.first)
		#expect(entry.backupFilePath == payload.path)
		#expect(entry.fileName == fixture.root.appendingPathComponent("a.txt").path)
	}

	// MARK: - Closing (VIEW-CLOSE-1 step 3)

	@Test func closingACloneKeepsThePayloadAndTheLastCloseDeletesIt() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n", in: fixture.workspace)
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)

		await fixture.workspace.cloneActiveToOtherView()
		#expect(fixture.workspace.tabs(.sub).contains(buffer.id))

		// Closing one view's tab leaves the buffer open in the other view: the payload stays
		// (NppIO.cpp:1178-1183).
		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .closed)
		#expect(FileManager.default.fileExists(atPath: payload.path))

		// The last reference going deletes it.
		#expect(await fixture.workspace.close(buffer.id, in: .sub) == .closed)
		#expect(!FileManager.default.fileExists(atPath: payload.path))
	}

	@Test func closingABufferWithSnapshotOffKeepsThePayload() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n", in: fixture.workspace)
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)

		// Snapshot mode off: no payload is deleted on close (VIEW-CLOSE-1 step 3 is snapshot mode's).
		controller.settings.enablesSessionSnapshot = false
		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .closed)
		#expect(FileManager.default.fileExists(atPath: payload.path))
	}

	// MARK: - SES-WRITE-1

	@Test func writingASessionKeepsThePreviousFileAsTheCorruptionBackup() throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let store = SessionStore(directory: fixture.directory)
		let first = NPCSessionData()
		first.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(first)
		let firstBytes = try #require(contents(fixture.directory.sessionFile))

		let second = NPCSessionData()
		second.mainViewFiles = [Self.file("/tmp/b.txt")]
		try store.write(second)

		#expect(contents(fixture.directory.sessionBackupFile) == firstBytes)
		let written = try store.read()
		#expect(try #require(written).mainViewFiles.first?.fileName == "/tmp/b.txt")
	}

	@Test func aFailedWriteLeavesFail2LoadAndRestoresTheBackup() throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let store = SessionStore(directory: fixture.directory)
		let first = NPCSessionData()
		first.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(first)
		try store.write(first)  // so a backup exists
		let good = try #require(contents(fixture.directory.sessionFile))
		#expect(contents(fixture.directory.sessionBackupFile) == good)

		// The write itself fails: SES-WRITE-1 step 4 moves the failed file aside and restores the
		// backup (Parameters.cpp:4986-4995).
		var operations = SessionFileOperations.system
		operations.write = { _, _ in throw SessionStoreError.writeFailed("injected") }
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(first) }

		#expect(FileManager.default.fileExists(atPath: fixture.directory.sessionFailedFile.path))
		#expect(contents(fixture.directory.sessionFile) == good)
		let restored = try store.read()
		#expect(try #require(restored).mainViewFiles.first?.fileName == "/tmp/a.txt")
	}

	@Test func aSessionCorruptOnDiskLoadsFromItsBackup() throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let store = SessionStore(directory: fixture.directory)
		let session = NPCSessionData()
		session.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(session)
		try store.write(session)  // a valid backup of the same content
		try Data("<NotepadPlus><Session>".utf8).write(to: fixture.directory.sessionFile)

		let read = try store.read()
		let recovered = try #require(read)
		#expect(recovered.mainViewFiles.first?.fileName == "/tmp/a.txt")
	}

	// MARK: - Capture (VIEW-QUIT-1 step 2)

	@Test func captureRecordsBothViewsAndEverythingABufferRemembers() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let a = try await open(
			"a.cpp", in: fixture, contents: Data("void f() {\nint x = 1;\n}\n".utf8))
		// The state a.cpp is shown with: bookmarks are marker 20 (ScintillaEditView.h:84), and the
		// folds and the selection belong to this view (Buffer::setPosition, Parameters.cpp:3666).
		let editor = fixture.workspace.pane(.main).editor
		editor.send(Sci.SCI_MARKERADD, wParam: 1, lParam: 20)
		editor.apply(
			EditorViewState(
				caretPosition: 6, anchorPosition: 2, selectionMode: Sci.SC_SEL_STREAM,
				firstVisibleLine: 0, xOffset: 12, foldedHeaderLines: [0]))
		a.setTabState(isPinned: true, isRTL: false, colour: -1)

		// A clone in the other view; the clone takes the focus, so the main view is activated again.
		await fixture.workspace.cloneActiveToOtherView()
		#expect(fixture.workspace.tabs(.sub).contains(a.id))
		fixture.workspace.activate(view: .main)

		// An untitled tab, renamed, with text of its own.
		let untitled = try await fixture.workspace.newDocument()
		try fixture.workspace.pane(.main).editor.setText(Data("first line\n".utf8))
		untitled.setUntitledTabRenamed(true)

		let session = controller.captureSession(of: fixture.workspace, browser: nil)

		#expect(session.activeView == 0)
		#expect(session.mainViewFiles.count == 2)
		let aEntry = try #require(session.mainViewFiles.first { $0.fileName.hasSuffix("a.cpp") })
		#expect(aEntry.languageName == "C++")
		#expect(aEntry.isPinned)
		#expect(aEntry.marks.map(\.intValue) == [1])
		#expect(aEntry.foldStates.map(\.intValue) == [0])
		#expect(aEntry.position.startPos == 2)
		#expect(aEntry.position.endPos == 6)
		#expect(aEntry.position.xOffset == 12)
		#expect(aEntry.position.selMode == Int64(Sci.SC_SEL_STREAM))
		let renamed = try #require(session.mainViewFiles.first { $0.fileName == untitled.name })
		#expect(renamed.isUntitledTabRenamed)
		#expect(renamed.marks.isEmpty)
		#expect(renamed.foldStates.isEmpty)
		// The clone is the same file in the sub view.
		#expect(session.subViewFiles.count == 1)
		#expect(session.subViewFiles.first?.fileName == aEntry.fileName)

		// An untitled buffer with no text is not in the session at all.
		let empty = try await fixture.workspace.newDocument()
		let withoutEmpty = controller.captureSession(of: fixture.workspace, browser: nil)
		#expect(!withoutEmpty.mainViewFiles.contains { $0.fileName == empty.name })
	}

	@Test func captureKeepsTheFileBrowserBlockOfThePreviousSession() throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let previous = NPCSessionData()
		previous.includeFileBrowser = true
		previous.fileBrowserSelectedItem = #"C:\src"#
		let root = NPCSessionFileBrowserRoot()
		root.root = #"C:\src"#
		root.expandedPaths = [#"C:\src\lib"#]
		previous.fileBrowserRoots = [root]

		let session = controller.captureSession(of: fixture.workspace, browser: previous)
		#expect(session.includeFileBrowser)
		#expect(session.fileBrowserSelectedItem == #"C:\src"#)
		#expect(session.fileBrowserRoots.first?.root == #"C:\src"#)
	}

	// MARK: - Settings

	@Test func notepadsDefaultsDecideSnapshotMode() {
		let settings = SessionSettings()
		#expect(settings.remembersCurrentSession)
		#expect(settings.enablesSessionSnapshot)
		#expect(settings.snapshotBackupTimingMilliseconds == 7000)
		#expect(settings.isSnapshotMode)
		#expect(settings.writesSession)

		// `-nosession` turns both off for the run (Parameters.h:871-873).
		var disabled = settings
		disabled.disablesSessionForThisRun = true
		#expect(!disabled.isSnapshotMode)
		#expect(!disabled.writesSession)

		// Snapshot off still remembers the session.
		var noSnapshot = settings
		noSnapshot.enablesSessionSnapshot = false
		#expect(!noSnapshot.isSnapshotMode)
		#expect(noSnapshot.writesSession)

		// Nothing remembered: neither.
		var forgetful = settings
		forgetful.remembersCurrentSession = false
		#expect(!forgetful.isSnapshotMode)
		#expect(!forgetful.writesSession)
	}

	@Test func theSettingsDirectoryIsTesserasOwnApplicationSupportFolder() throws {
		let directory = SettingsDirectory.applicationSupport
		#expect(directory.url.lastPathComponent == "Tessera")
		#expect(directory.url.deletingLastPathComponent().path.hasSuffix("/Library/Application Support"))
		#expect(directory.sessionFile.lastPathComponent == "session.xml")
		#expect(directory.sessionBackupFile.lastPathComponent == "session.xml.inCaseOfCorruption.bak")
		#expect(directory.sessionFailedFile.lastPathComponent == "session.xml.fail2Load")
		#expect(directory.backupDirectory.lastPathComponent == "backup")
		#expect(directory.launchingMarker.lastPathComponent == "launching")

		// Creating it on demand makes the folder and its backup folder.
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let custom = SettingsDirectory(url: root.appendingPathComponent("nested/settings"))
		try custom.createIfNeeded()
		#expect(FileManager.default.fileExists(atPath: custom.backupDirectory.path))
	}

	// MARK: - Fixtures

	private static func file(_ name: String) -> NPCSessionFile {
		let file = NPCSessionFile()
		file.fileName = name
		return file
	}
}
