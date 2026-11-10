import AppKit
import Foundation
import NppCore
import Testing
import XCTest

@testable import EditorKit

/// The final correction round's regression controls: a two-phase restore that leaves the live
/// workspace alone, renamed untitled entries, an interrupted recovery, membership publication on
/// every committed close, and mark/fold unknown content matched by line.
@MainActor
struct SessionFinalTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Fixtures

	@MainActor
	private struct Fixture {
		let root: URL
		let directory: SettingsDirectory
		let workspace: Workspace
		let decisions: TestDecisions
	}

	private func fixture() throws -> Fixture {
		let root = try TestSupport.temporaryDirectory()
		let directory = SettingsDirectory(
			url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		let decisions = TestDecisions()
		return Fixture(
			root: root, directory: directory,
			workspace: try TestSupport.workspace(decisions), decisions: decisions)
	}

	private func controller(
		_ fixture: Fixture, operations: SessionFileOperations = .system
	) -> SessionController {
		let controller = SessionController(
			directory: fixture.directory, operations: operations)
		try? controller.prepareDirectories()
		return controller
	}

	private func open(
		_ path: String, in fixture: Fixture, contents: String = "one\ntwo\nthree\n"
	) async throws -> Buffer {
		let url = fixture.root.appendingPathComponent(path)
		try FileManager.default.createDirectory(
			at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
		try Data(contents.utf8).write(to: url)
		let opened = await fixture.workspace.open(url: url)
		return try #require(opened)
	}

	private func write(_ text: String, to url: URL) throws {
		try Data(text.utf8).write(to: url)
	}

	/// A session with one `<File>` per entry, all in the main view.
	private func sessionFile(_ entries: [String], activeView: Int = 0) -> String {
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

	private func fileEntry(
		_ path: String, payload: String = "", renamed: Bool = false, children: String = ""
	) -> String {
		let renamedAttribute = renamed ? #" untitleTabRenamed="yes""# : ""
		return """
		            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(path)" backupFilePath="\(payload)" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no"\(renamedAttribute) mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">\(children)</File>
		"""
	}

	private func bookmarkedLines(of buffer: Buffer) -> [Int] {
		let editor = buffer.editor
		let mask = 1 << SessionController.bookmarkMarker
		var lines: [Int] = []
		var line = editor.send(Sci.SCI_MARKERNEXT, wParam: 0, lParam: mask)
		while line >= 0 {
			lines.append(line)
			line = editor.send(Sci.SCI_MARKERNEXT, wParam: line + 1, lParam: mask)
		}
		return lines
	}

	// MARK: - 1: a failed restore leaves the live workspace alone

	@Test func aFailedRestoreLeavesAnOpenBufferExactlyAsItWas() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)

		// A is open, modified, read-only, bookmarked and selected.
		let a = try await open("A.txt", in: fixture, contents: "original\n")
		try a.editor.setText(Data("live edits\n".utf8))
		a.editor.send(Sci.SCI_MARKERADD, wParam: 1, lParam: SessionController.bookmarkMarker)
		fixture.workspace.pane(.main).editor.apply(
			EditorViewState(caretPosition: 4, anchorPosition: 1, firstVisibleLine: 0, xOffset: 5))
		a.editor.isReadOnly = true
		let textBefore = a.text
		let viewStateBefore = fixture.workspace.pane(.main).editor.readViewState()
		let referencesBefore = fixture.workspace.store.references(of: a)
		let tabsBefore = fixture.workspace.main.buffers

		// The session lists that same A, then a B whose payload cannot be read.
		let badPayload = fixture.directory.backupDirectory.appendingPathComponent(
			"B.txt@2024-01-01_000000")
		try FileManager.default.createDirectory(at: badPayload, withIntermediateDirectories: true)
		try write(
			sessionFile([
				fileEntry(a.fileURL!.path),
				fileEntry(fixture.root.appendingPathComponent("B.txt").path, payload: badPayload.path),
			]),
			to: fixture.directory.sessionFile)

		var reported: [Error] = []
		controller.reportError = { reported.append($0) }
		let restored = await controller.restore(into: fixture.workspace)

		#expect(restored == nil)
		#expect(!reported.isEmpty)
		// The live buffer is the same object, with the same text, dirty state, read-only flag,
		// bookmarks, selection, references and tab.
		#expect(fixture.workspace.activeBuffer === a)
		#expect(a.text == textBefore)
		#expect(a.isDirty)
		#expect(a.isReadOnly)
		#expect(bookmarkedLines(of: a) == [1])
		#expect(fixture.workspace.pane(.main).editor.readViewState() == viewStateBefore)
		#expect(fixture.workspace.store.references(of: a) == referencesBefore)
		#expect(fixture.workspace.main.buffers == tabsBefore)
		// And no buffer was left behind by the preparation.
		#expect(fixture.workspace.store.buffers.count == 1)
		#expect(fixture.workspace.store.buffers.first === a)
	}

	@Test func aSuccessfulRestoreReplacesAnOpenBufferWithAStoreOwnedDocument() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)

		let a = try await open("A.txt", in: fixture, contents: "on disk\n")
		try a.editor.setText(Data("unsaved edits\n".utf8))
		#expect(a.isDirty)
		let url = try #require(a.fileURL)

		// The session holds that file in both views — a clone — captured the way the app writes it,
		// so the stored timestamp is the file's own.
		await fixture.workspace.cloneActiveToOtherView()
		#expect(fixture.workspace.tabs(.sub).contains(a.id))
		try controller.writeSession(of: fixture.workspace)

		let restored = await controller.restore(into: fixture.workspace)
		#expect(restored != nil)

		// The restored A is a new, store-owned buffer loaded from the file, not the edited one.
		let restoredA = try #require(fixture.workspace.activeBuffer(.main))
		#expect(restoredA !== a)
		#expect(fixture.workspace.activeBuffer(.sub) === restoredA)
		#expect(fixture.workspace.store.isOpen(restoredA))
		#expect(!fixture.workspace.store.isOpen(a))
		#expect(fixture.workspace.store.buffers.count == 1)
		#expect(restoredA.text == Data("on disk\n".utf8))
		#expect(!restoredA.isDirty)

		// Editing, capturing and saving all work on the restored document.
		try restoredA.editor.setText(Data("edited after restore\n".utf8))
		#expect(restoredA.isDirty)
		let captured = controller.captureSession(of: fixture.workspace)
		#expect(captured.mainViewFiles.first?.fileName == url.path)
		#expect(captured.subViewFiles.first?.fileName == url.path)
		try restoredA.save()
		#expect(try Data(contentsOf: url) == Data("edited after restore\n".utf8))
		#expect(!restoredA.isDirty)
	}

	// MARK: - 2: a renamed untitled entry

	@Test func aRenamedUntitledEntryRestoresAsAnUntitledBufferNamedNotes() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let payload = fixture.directory.backupDirectory.appendingPathComponent(
			"Notes@2024-03-01_123456")
		try write("notes text\n", to: payload)
		try write(
			sessionFile([fileEntry("Notes", payload: payload.path, renamed: true)]),
			to: fixture.directory.sessionFile)

		let controller = controller(fixture)
		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		_ = await controller.restore(into: workspace)

		let restored = try #require(workspace.activeBuffer)
		#expect(restored.isUntitled)
		#expect(restored.name == "Notes")
		#expect(restored.needsSaveAs)
		#expect(restored.isDirty)
		#expect(restored.text == Data("notes text\n".utf8))
		#expect(restored.isUntitledTabRenamed)
		// An untitled buffer has no file to check, so nothing asks about a deleted one.
		#expect(decisions.keepCalls.isEmpty)

		// Capture keeps the renamed untitled entry, and restoring that again is the same buffer.
		controller.settings.enablesSessionSnapshot = true
		let captured = controller.captureSession(of: workspace)
		let entry = try #require(captured.mainViewFiles.first)
		#expect(entry.fileName == "Notes")
		#expect(entry.isUntitledTabRenamed)
		try controller.writeSession(of: workspace)

		let secondWorkspace = try TestSupport.workspace(TestDecisions())
		let second = SessionController(directory: fixture.directory)
		_ = await second.restore(into: secondWorkspace)
		let again = try #require(secondWorkspace.activeBuffer)
		#expect(again.isUntitled)
		#expect(again.name == "Notes")
		#expect(again.text == Data("notes text\n".utf8))
	}

	@Test func anUntitledLoadFailureIsPropagatedAndNeverBecomesANamedFile() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		// A renamed untitled entry whose payload cannot be read.
		let payload = fixture.directory.backupDirectory.appendingPathComponent(
			"Notes@2024-03-01_123456")
		try FileManager.default.createDirectory(at: payload, withIntermediateDirectories: true)
		try write(
			sessionFile([fileEntry("Notes", payload: payload.path, renamed: true)]),
			to: fixture.directory.sessionFile)

		let controller = controller(fixture)
		var reported: [Error] = []
		controller.reportError = { reported.append($0) }
		let workspace = try TestSupport.workspace(TestDecisions())
		let restored = await controller.restore(into: workspace)

		#expect(restored == nil)
		#expect(!reported.isEmpty)
		// Nothing was created for it, named or otherwise.
		#expect(workspace.store.buffers.count == 1)
		#expect(workspace.store.buffers.first?.isUntitled == true)
		#expect(workspace.store.buffers.first?.name == "new 1")
	}

	// MARK: - 3: an interrupted recovery still finds the good backup

	@Test func aRecoveryInterruptedAfterQuarantineStillRecoversTheGoodBackup() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// A readable session with content this build does not know, copied into the backup.
		try write(
			sessionFile([fileEntry("/tmp/a.txt", children: "<Extra keep=\"1\" />")]),
			to: directory.sessionFile)
		let session = try #require(try store.read())
		try store.write(session)
		#expect(FileManager.default.fileExists(atPath: directory.sessionBackupFile.path))

		// The primary is corrupt, and the recovery is interrupted after the quarantine: the copy of
		// the backup back to the primary fails.
		try write("<NotepadPlus><Session>", to: directory.sessionFile)
		var operations = SessionFileOperations.system
		let realCopy = operations.copy
		operations.copy = { source, target in
			if target == directory.sessionFile {
				throw SessionStoreError.restoreFailed("injected")
			}
			try realCopy(source, target)
		}
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(session) }
		#expect(!FileManager.default.fileExists(atPath: directory.sessionFile.path))
		#expect(FileManager.default.fileExists(atPath: directory.sessionBackupFile.path))

		// A fresh reader still finds the good backup, and the next successful write preserves its
		// unknown content.
		let fresh = SessionStore(directory: directory)
		let recovered = try #require(try fresh.read())
		#expect(recovered.mainViewFiles.first?.fileName == "/tmp/a.txt")
		try fresh.write(recovered)
		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"keep="1""#))
	}

	@Test func anUnreadableBackupIsNotTreatedAsGood() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// Neither file is a session: the read fails instead of pretending to recover.
		try write("not xml", to: directory.sessionFile)
		try write("still not xml", to: directory.sessionBackupFile)
		#expect(throws: (any Error).self) { _ = try store.read() }
		// And the bytes that were there are still there.
		#expect(try String(contentsOf: directory.sessionBackupFile, encoding: .utf8) == "still not xml")
	}

	// MARK: - 4: membership is published after every committed close

	@Test func closingACleanBufferRemovesItFromThePersistedSession() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await open("A.txt", in: fixture)
		let b = try await open("B.txt", in: fixture)
		#expect(!a.isDirty)
		try controller.writeSession(of: fixture.workspace)
		#expect(try #require(try controller.session.read()).mainViewFiles.count == 2)

		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(a.id, in: .main) == .closed)

		let persisted = try #require(try controller.session.read())
		let names = persisted.mainViewFiles.compactMap(\.fileName)
		#expect(names == [try #require(b.fileURL).path])
	}

	@Test func closingOneCloneRemovesThatEntryAndKeepsTheOtherWithItsPayload() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await open("A.txt", in: fixture)
		try a.editor.setText(Data("edited\n".utf8))
		let payloadResult = try controller.snapshot(a, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		await fixture.workspace.cloneActiveToOtherView()
		#expect(fixture.workspace.tabs(.sub).contains(a.id))
		try controller.writeSession(of: fixture.workspace)

		// Closing the main view's tab leaves the buffer open in the sub view.
		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(a.id, in: .main) == .closed)

		let persisted = try #require(try controller.session.read())
		#expect(persisted.mainViewFiles.isEmpty)
		#expect(persisted.subViewFiles.count == 1)
		#expect(persisted.subViewFiles.first?.backupFilePath == payload.path)
		#expect(FileManager.default.fileExists(atPath: payload.path))
	}

	@Test func aCancelledCloseLeavesMembershipAndPayloadUnchanged() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await open("A.txt", in: fixture)
		try a.editor.setText(Data("edited\n".utf8))
		let payloadResult = try controller.snapshot(a, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		try controller.writeSession(of: fixture.workspace)
		let before = try Data(contentsOf: fixture.directory.sessionFile)

		fixture.decisions.saveBeforeCloseAnswer = .cancel
		#expect(await fixture.workspace.close(a.id, in: .main) == .cancelled)

		#expect(try Data(contentsOf: fixture.directory.sessionFile) == before)
		#expect(FileManager.default.fileExists(atPath: payload.path))
		#expect(a.backupFilePath == payload.path)
	}

	// MARK: - 5: mark and fold unknown content follows its line

	@Test func unknownMarkAndFoldContentFollowsItsLineNotItsPosition() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// Line 10 and line 20 each carry their own unknown attribute, and line 10 carries an unknown
		// child element that happens to be named `line` too.
		let children = """
			<Mark line="10" note="A"><line future="A" /></Mark>
			<Mark line="20" note="B" />
			<Fold line="10" foldNote="C" />
			<Fold line="20" foldNote="D" />
			"""
		try write(
			sessionFile([fileEntry("/tmp/a.txt", children: children)]),
			to: directory.sessionFile)
		let session = try #require(try store.read())

		// Line 10 is removed; line 20 stays.
		let entry = try #require(session.mainViewFiles.first)
		entry.marks = [NSNumber(value: 20)]
		entry.foldStates = [NSNumber(value: 20)]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"note="B""#))
		#expect(written.contains(#"foldNote="D""#))
		#expect(!written.contains(#"note="A""#))
		#expect(!written.contains(#"foldNote="C""#))
		#expect(!written.contains(#"future="A""#))
	}

	@Test func unknownMarkAndFoldContentSurvivesReordering() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let children = """
			<Mark line="10" note="A"><line future="A" /></Mark>
			<Mark line="20" note="B" />
			<Fold line="10" foldNote="C" />
			<Fold line="20" foldNote="D" />
			"""
		try write(
			sessionFile([fileEntry("/tmp/a.txt", children: children)]),
			to: directory.sessionFile)
		let session = try #require(try store.read())

		// The two lines swap places: each must keep its own unknown content.
		let entry = try #require(session.mainViewFiles.first)
		entry.marks = [NSNumber(value: 20), NSNumber(value: 10)]
		entry.foldStates = [NSNumber(value: 20), NSNumber(value: 10)]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		let marks = Self.blocks(of: written, element: "Mark")
		#expect(marks.count == 2)
		#expect(marks[0].contains(#"line="20""#) && marks[0].contains(#"note="B""#))
		#expect(marks[1].contains(#"line="10""#) && marks[1].contains(#"note="A""#))
		#expect(marks[1].contains(#"future="A""#))
		let folds = Self.blocks(of: written, element: "Fold")
		#expect(folds.count == 2)
		#expect(folds[0].contains(#"foldNote="D""#))
		#expect(folds[1].contains(#"foldNote="C""#))
	}

	/// Each written `<element …>` block: one line when it is self-closing, through its closing tag
	/// when it carries children.
	private static func blocks(of xml: String, element: String) -> [String] {
		var blocks: [String] = []
		var search = xml.startIndex
		while let start = xml.range(of: "<\(element) ", range: search..<xml.endIndex) {
			let lineEnd = xml.range(of: "\n", range: start.lowerBound..<xml.endIndex)
			let endOfLine = lineEnd?.lowerBound ?? xml.endIndex
			if xml[start.lowerBound..<endOfLine].contains("/>") {
				blocks.append(String(xml[start.lowerBound..<endOfLine]))
				search = endOfLine
				continue
			}
			guard let close = xml.range(of: "</\(element)>", range: start.lowerBound..<xml.endIndex)
			else { break }
			blocks.append(String(xml[start.lowerBound..<close.upperBound]))
			search = close.upperBound
		}
		return blocks
	}
}

// MARK: - 6: the reentrancy probe, in a disposable child process

/// The reentrant session read, run only as the child process the Swift Testing test below spawns.
///
/// It is an XCTest case on purpose: `xctest` can select one XCTest method, so the child runs this
/// probe alone. Run in the ordinary suite it is skipped, so a regression cannot hang the suite's own
/// runner — the parent test bounds and reaps the child instead.
final class SessionReentrancyProbe: XCTestCase {
	func testReentrantNetworkPathQuestion() throws {
		try XCTSkipUnless(
			ProcessInfo.processInfo.environment["TESSERA_SESSION_REENTRANCY_CHILD"] == "1",
			"runs only in the child process")

		let root = URL(fileURLWithPath: NSTemporaryDirectory())
			.appendingPathComponent("TesseraReentrancy-\(UUID().uuidString)", isDirectory: true)
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()

		let session = NPCSessionData()
		let unc = NPCSessionFile()
		unc.fileName = #"\\server\share\a.txt"#
		session.mainViewFiles = [unc]
		try NPCSession.write(session, toPath: directory.sessionFile.path)

		var answered = false
		_ = try NPCSession.readSession(
			atPath: directory.sessionFile.path,
			backupDirectory: directory.backupDirectory.path,
			allowsNetworkPaths: { _ in
				// The question reads a session itself: the same entry point, reentrant.
				_ = try? NPCSession.readSession(
					atPath: directory.sessionFile.path,
					backupDirectory: directory.backupDirectory.path,
					allowsNetworkPaths: nil)
				answered = true
				return true
			})
		XCTAssertTrue(answered, "the network-path question never ran")
	}
}

@MainActor
struct SessionReentrancyTests {
	/// The parent: a child process runs the probe with a hard deadline. If the session lock were not
	/// reentrant the child would hang, be terminated and reaped here, and this test would fail — with
	/// no stranded worker in this process and no hang of the suite's own runner.
	@Test func aNetworkPathQuestionCanReadASessionItselfInAChildProcess() throws {
		// Never spawn from the child: it must not recurse.
		guard ProcessInfo.processInfo.environment["TESSERA_SESSION_REENTRANCY_CHILD"] != "1" else {
			return
		}
		let bundle = Bundle(for: SessionReentrancyProbe.self).bundleURL
		try #require(bundle.pathExtension == "xctest", "the tests do not run from an xctest bundle")

		let process = Process()
		process.executableURL = URL(fileURLWithPath: "/usr/bin/xcrun")
		process.arguments = [
			"xctest", "-XCTest", "SessionReentrancyProbe/testReentrantNetworkPathQuestion",
			bundle.path,
		]
		var environment = ProcessInfo.processInfo.environment
		environment["TESSERA_SESSION_REENTRANCY_CHILD"] = "1"
		process.environment = environment
		process.standardOutput = FileHandle.nullDevice
		process.standardError = FileHandle.nullDevice

		try process.run()
		let deadline = Date().addingTimeInterval(30)
		while process.isRunning, Date() < deadline {
			Thread.sleep(forTimeInterval: 0.05)
		}
		if process.isRunning {
			process.terminate()
			let grace = Date().addingTimeInterval(5)
			while process.isRunning, Date() < grace {
				Thread.sleep(forTimeInterval: 0.05)
			}
			if process.isRunning {
				kill(process.processIdentifier, SIGKILL)
			}
			process.waitUntilExit()
			Issue.record("the reentrant session read hung and was killed")
			return
		}
		process.waitUntilExit()
		#expect(process.terminationStatus == 0, "the probe failed in the child process")
	}
}
