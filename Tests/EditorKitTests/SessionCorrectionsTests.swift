import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// The regression controls for the core corrections round: the session layer's concurrency, recovery,
/// identity, metadata and file-safety rules. Every one fails without its fix.
@MainActor
struct SessionCorrectionsTests {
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
		_ fixture: Fixture, settings: SessionSettings = SessionSettings(),
		operations: SessionFileOperations = .system
	) -> SessionController {
		let controller = SessionController(
			directory: fixture.directory, settings: settings, operations: operations)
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

	private func edit(_ buffer: Buffer, _ text: String) throws {
		try buffer.editor.setText(Data(text.utf8))
	}

	private func write(_ xml: String, to url: URL) throws {
		try Data(xml.utf8).write(to: url)
	}

	private func sessionFile(_ body: String) -> String {
		"""
		<?xml version="1.0" encoding="UTF-8"?>
		<NotepadPlus>
		    <Session activeView="0">
		        <mainView activeIndex="0">
		\(body)
		        </mainView>
		        <subView activeIndex="0" />
		    </Session>
		</NotepadPlus>

		"""
	}

	private func fileEntry(
		_ path: String, extra: String = "", children: String = ""
	) -> String {
		"""
		            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(path)" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no"\(extra)>\(children)</File>
		"""
	}

	// MARK: - 1 and 2: concurrency and reentrancy

	/// The session reader and writer run beside the encoding layer, on several threads, with the same
	/// answer every time. The reader used the encoding layer's one shared converter; it must not.
	@Test func concurrentSessionReadsAndEncodingLoadsAgree() async throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()

		let session = NPCSessionData()
		let first = NPCSessionFile()
		// A path with a supplementary character and a non-ASCII language name.
		first.fileName = "/tmp/日本語/𝒜 report.txt"
		first.languageName = "C++"
		let second = NPCSessionFile()
		second.fileName = "/tmp/Проверка/a.txt"
		session.mainViewFiles = [first, second]
		let url = directory.sessionFile
		try NPCSession.write(session, toPath: url.path)

		let japanese = String(repeating: "日本語のテキストです。", count: 40)
		let bytes = Data(japanese.data(using: .shiftJIS)!)
		let expectedText = Data(japanese.utf8)
		let options = NPCLoadOptions()
		options.detectsEncoding = false
		options.forcedCodePage = 932
		let expectedDocument = try NPCEncoding.loadBytes(bytes, options: options).documentBytes

		let failures = ConcurrencyFailures()
		DispatchQueue.concurrentPerform(iterations: 8) { worker in
			for _ in 0..<25 {
				do {
					let read = try NPCSession.readSession(
						atPath: url.path, backupDirectory: directory.backupDirectory.path,
						allowsNetworkPaths: nil)
					if read.mainViewFiles.count != 2
						|| read.mainViewFiles[0].fileName != "/tmp/日本語/𝒜 report.txt"
						|| read.mainViewFiles[0].languageName != "C++"
						|| read.mainViewFiles[1].fileName != "/tmp/Проверка/a.txt"
					{
						failures.add(
							"worker \(worker): session read returned another answer: "
								+ "\(read.mainViewFiles.count) entries, first "
								+ "\(read.mainViewFiles.first?.fileName ?? "nil")")
					}
				} catch {
					failures.add("worker \(worker): session read failed: \(error)")
				}
				do {
					let loaded = try NPCEncoding.loadBytes(bytes, options: options)
					if loaded.documentBytes != expectedDocument || loaded.documentBytes != expectedText {
						failures.add("worker \(worker): encoding load returned another answer")
					}
					let written = try NPCEncoding.fileBytes(
						forDocument: expectedDocument, uniMode: .utf16LE, codePage: -1)
					if written.isEmpty {
						failures.add("worker \(worker): encoding write returned nothing")
					}
				} catch {
					failures.add("worker \(worker): encoding failed: \(error)")
				}
			}
		}
		#expect(failures.isEmpty, "\(failures.count) wrong answers; first: \(failures.first)")
	}

	// The reentrancy control lives in SessionFinalTests: it runs in a disposable child process, so a
	// regression cannot strand a worker inside this suite's runner.

	// MARK: - 3: the good backup survives a corrupt primary

	@Test func aCorruptPrimaryIsNeverCopiedOverTheGoodBackup() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let good = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/good.txt"
		good.mainViewFiles = [file]
		try store.write(good)
		try store.write(good)  // the backup now holds `good`
		let goodBytes = try Data(contentsOf: directory.sessionBackupFile)

		// The primary is corrupt on disk (a crash in another program).
		try write("<NotepadPlus><Session>", to: directory.sessionFile)
		let recovered = try store.read()
		#expect(try #require(recovered).mainViewFiles.first?.fileName == "/tmp/good.txt")

		// A write that fails must restore the good backup, never the corrupt primary.
		var operations = SessionFileOperations.system
		operations.write = { _, _ in throw SessionStoreError.writeFailed("injected") }
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(good) }
		#expect(try Data(contentsOf: directory.sessionFile) == goodBytes)
		#expect(try Data(contentsOf: directory.sessionBackupFile) == goodBytes)

		// And a write that succeeds must not have replaced the good backup with the corrupt bytes.
		store.operations = .system
		try store.write(good)
		let readBack = try store.read()
		#expect(try #require(readBack).mainViewFiles.first?.fileName == "/tmp/good.txt")
	}

	@Test func aRewriteAfterRecoveringFromTheBackupKeepsItsUnknownXML() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// The backup carries content this build does not know; the primary is unreadable.
		let backup = sessionFile(
			fileEntry("/tmp/a.txt", extra: #" futureAttribute="kept""#, children: "<Extra />"))
		try write(backup, to: directory.sessionBackupFile)
		try write("not xml at all", to: directory.sessionFile)

		let session = try #require(try store.read())
		#expect(session.mainViewFiles.first?.fileName == "/tmp/a.txt")
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"futureAttribute="kept""#))
		#expect(written.contains("<Extra />"))
	}

	// MARK: - 4: a restored untitled buffer stays untitled

	@Test func aRestoredUntitledBufferStaysUntitledAndNeedsSaveAs() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let untitled = try await fixture.workspace.newDocument()
		try fixture.workspace.pane(.main).editor.setText(Data("untitled text\n".utf8))
		untitled.setUntitledTabRenamed(true)
		let name = untitled.name
		_ = try controller.snapshot(untitled, of: fixture.workspace)
		try controller.writeSession(of: fixture.workspace)

		for attempt in 1...2 {
			let decisions = TestDecisions()
			let workspace = try TestSupport.workspace(decisions)
			let relaunched = SessionController(directory: fixture.directory)
			_ = await relaunched.restore(into: workspace)

			let restored = try #require(workspace.activeBuffer)
			#expect(restored.isUntitled, "attempt \(attempt)")
			#expect(restored.name == name, "attempt \(attempt)")
			#expect(restored.needsSaveAs, "attempt \(attempt)")
			#expect(restored.isDirty, "attempt \(attempt)")
			#expect(restored.text == Data("untitled text\n".utf8), "attempt \(attempt)")
			#expect(restored.isUntitledTabRenamed, "attempt \(attempt)")
			// An untitled buffer has no file to check, so nothing asks to keep a deleted file.
			#expect(decisions.keepCalls.isEmpty, "attempt \(attempt)")

			// Capturing it again keeps the untitled name, and restoring that is untitled too.
			try relaunched.writeSession(of: workspace)
			let captured = try #require(try relaunched.session.read())
			#expect(captured.mainViewFiles.first?.fileName == name, "attempt \(attempt)")
		}
	}

	// MARK: - 5: a failed session write is retried

	@Test func aFailedSessionWriteIsRetriedAtTheNextSnapshotMoment() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let failures = ConcurrencyCounter(start: 1)
		var operations = SessionFileOperations.system
		let realWrite = operations.write
		operations.write = { session, url in
			if failures.take() {
				throw SessionStoreError.writeFailed("injected")
			}
			try realWrite(session, url)
		}
		let controller = controller(fixture, operations: operations)
		var reported: [Error] = []
		controller.reportError = { reported.append($0) }

		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
		// The first snapshot writes the payload, then fails to publish it in session.xml.
		#expect(throws: (any Error).self) { try controller.snapshot(buffer, of: fixture.workspace) }
		#expect(!FileManager.default.fileExists(atPath: fixture.directory.sessionFile.path))
		#expect(reported.count == 1)

		// The next moment has nothing new to write, and still publishes the payload.
		_ = try controller.snapshot(buffer, of: fixture.workspace)
		let published = try #require(try controller.session.read())
		#expect(published.mainViewFiles.first?.backupFilePath == buffer.backupFilePath)

		// A crash now recovers the edits.
		let workspace = try TestSupport.workspace(TestDecisions())
		let relaunched = SessionController(directory: fixture.directory)
		_ = await relaunched.restore(into: workspace)
		#expect(workspace.activeBuffer?.text == Data("edited\n".utf8))
	}

	// MARK: - 6: SES-EX-1, two payloads for two files with one basename

	@Test func twoBuffersWithOneBasenameGetDistinctPayloadsAndBothRestore() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let instant = Date(timeIntervalSince1970: 1_709_307_296)
		controller.snapshots.now = { instant }

		let first = try await open("one/report.txt", in: fixture, contents: "first\n")
		try edit(first, "first edited\n")
		let second = try await open("two/report.txt", in: fixture, contents: "second\n")
		try edit(second, "second edited\n")

		let firstResult = try controller.snapshot(first, of: fixture.workspace)
		let secondResult = try controller.snapshot(second, of: fixture.workspace)
		let firstPayload = try #require(firstResult.url)
		let secondPayload = try #require(secondResult.url)
		#expect(firstPayload != secondPayload)
		#expect(firstPayload.lastPathComponent.hasSuffix("report.txt@2024-03-01_123456"))
		#expect(secondPayload.lastPathComponent.hasSuffix("report.txt@2024-03-01_123456-2"))
		#expect(try Data(contentsOf: firstPayload) == Data("first edited\n".utf8))
		#expect(try Data(contentsOf: secondPayload) == Data("second edited\n".utf8))
		let firstOriginal = try Data(contentsOf: try #require(first.fileURL))
		let secondOriginal = try Data(contentsOf: try #require(second.fileURL))

		// A crash and a relaunch restore both, each with its own bytes.
		let workspace = try TestSupport.workspace(TestDecisions())
		let relaunched = SessionController(directory: fixture.directory)
		_ = await relaunched.restore(into: workspace)
		let texts = workspace.store.buffers.map { String(decoding: $0.text, as: UTF8.self) }.sorted()
		#expect(texts == ["first edited\n", "second edited\n"])
		#expect(try Data(contentsOf: try #require(first.fileURL)) == firstOriginal)
		#expect(try Data(contentsOf: try #require(second.fileURL)) == secondOriginal)
	}

	// MARK: - 7: file identity, not a lowercased name

	@Test func restoreUsesFileIdentityAndKeepsACloneShared() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		controller.settings.enablesSessionSnapshot = false

		let upper = try await open("A.txt", in: fixture, contents: "upper\n")
		let lower = try await open("a.txt", in: fixture, contents: "lower\n")
		let caseSensitive = !DocumentPath.comparesCaseInsensitively(upper.fileURL!)
		if caseSensitive {
			#expect(upper.fileURL != lower.fileURL)
		}
		// A clone of the upper file in the other view: one buffer, two views.
		await fixture.workspace.activate(upper.id, in: .main)
		await fixture.workspace.cloneActiveToOtherView()
		try controller.writeSession(of: fixture.workspace)

		let workspace = try TestSupport.workspace(TestDecisions())
		let relaunched = SessionController(directory: fixture.directory)
		_ = await relaunched.restore(into: workspace)

		// The clone is one buffer in both views.
		let mainIDs = Set(workspace.main.buffers)
		let subIDs = Set(workspace.sub.buffers)
		#expect(mainIDs.intersection(subIDs).count == 1)
		if caseSensitive {
			// Two different files stay two different buffers with their own text.
			let texts = workspace.store.buffers.map { String(decoding: $0.text, as: UTF8.self) }.sorted()
			#expect(texts == ["lower\n", "upper\n"])
		}
	}

	// MARK: - 8: unknown content follows its file

	@Test func unknownContentFollowsItsFileNotItsPosition() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// A has an unknown attribute, B has another.
		let original = sessionFile(
			fileEntry("/tmp/A.txt", extra: #" keepForA="1""#) + "\n"
				+ fileEntry("/tmp/B.txt", extra: #" keepForB="1""#))
		try write(original, to: directory.sessionFile)
		let session = try #require(try store.read())

		// A is replaced by C, and B stays in the same place.
		let c = NPCSessionFile()
		c.fileName = "/tmp/C.txt"
		let b = try #require(session.mainViewFiles.last)
		session.mainViewFiles = [c, b]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(!written.contains(#"keepForA="1""#))
		#expect(written.contains(#"keepForB="1""#))
	}

	@Test func unknownContentFollowsAFileMovedToTheOtherView() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let original = sessionFile(
			fileEntry("/tmp/A.txt", extra: #" keepForA="1""#) + "\n"
				+ fileEntry("/tmp/B.txt", extra: #" keepForB="1""#))
		try write(original, to: directory.sessionFile)
		let session = try #require(try store.read())

		// A moves from the main view to the sub view.
		let a = try #require(session.mainViewFiles.first)
		session.mainViewFiles = [try #require(session.mainViewFiles.last)]
		session.subViewFiles = [a]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"keepForA="1""#))
	}

	@Test func unknownChildrenOfMarkAndFoldSurvive() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let original = sessionFile(
			fileEntry(
				"/tmp/a.txt",
				children: """
					<Mark line="3" markerNote="kept"><MarkerMeta kind="x" /></Mark>
					<Fold line="4" foldNote="kept" />
					"""))
		try write(original, to: directory.sessionFile)
		let session = try #require(try store.read())
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"markerNote="kept""#))
		#expect(written.contains("<MarkerMeta kind=\"x\" />"))
		#expect(written.contains(#"foldNote="kept""#))
	}

	// MARK: - 9: per-view scroll and map metadata

	@Test func captureKeepsNonDefaultScrollAndMapMetadata() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\ntwo\nthree\n".utf8).write(to: url)

		// A session with values this build has no engine for yet.
		let xml = """
			<?xml version="1.0" encoding="UTF-8"?>
			<NotepadPlus>
			    <Session activeView="0">
			        <mainView activeIndex="0">
			            <File firstVisibleLine="2" xOffset="9" scrollWidth="37" startPos="1" endPos="5" selMode="0" offset="1234" wrapCount="3" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(url.path)" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="7" mapFirstVisibleDocLine="8" mapLastVisibleDocLine="9" mapNbLine="10" mapHigherPos="11" mapWidth="12" mapHeight="13" mapKByteInDoc="14" mapWrapIndentMode="15" mapIsWrap="yes" />
			        </mainView>
			        <subView activeIndex="0" />
			    </Session>
			</NotepadPlus>

			"""
		try write(xml, to: fixture.directory.sessionFile)

		let controller = controller(fixture)
		controller.settings.enablesSessionSnapshot = false
		_ = await controller.restore(into: fixture.workspace)
		let captured = controller.captureSession(of: fixture.workspace)
		let entry = try #require(captured.mainViewFiles.first)
		#expect(entry.position.firstVisibleLine == 2)
		#expect(entry.position.xOffset == 9)
		#expect(entry.position.scrollWidth == 37)
		#expect(entry.position.offset == 1234)
		#expect(entry.position.wrapCount == 3)
		#expect(entry.mapPosition.firstVisibleDisplayLine == 7)
		#expect(entry.mapPosition.firstVisibleDocLine == 8)
		#expect(entry.mapPosition.lastVisibleDocLine == 9)
		#expect(entry.mapPosition.nbLine == 10)
		#expect(entry.mapPosition.higherPos == 11)
		#expect(entry.mapPosition.width == 12)
		#expect(entry.mapPosition.height == 13)
		#expect(entry.mapPosition.kByteInDoc == 14)
		#expect(entry.mapPosition.wrapIndentMode == 15)
		#expect(entry.mapPosition.isWrap)
		// The engine-backed values are the ones the view really shows.
		#expect(entry.position.startPos == 1)
		#expect(entry.position.endPos == 5)
	}

	// MARK: - 10: a failed restore leaves no phantom buffers

	@Test func aFailedRestoreLeavesNoPhantomBuffers() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let goodURL = fixture.root.appendingPathComponent("good.txt")
		try Data("good\n".utf8).write(to: goodURL)
		// The second entry's payload is a directory: it cannot be read.
		let badPayload = fixture.directory.backupDirectory.appendingPathComponent("bad.txt@2024-01-01_000000")
		try FileManager.default.createDirectory(at: badPayload, withIntermediateDirectories: true)

		let xml = """
			<?xml version="1.0" encoding="UTF-8"?>
			<NotepadPlus>
			    <Session activeView="0">
			        <mainView activeIndex="0">
			            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(goodURL.path)" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" />
			            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="\(fixture.root.appendingPathComponent("bad.txt").path)" backupFilePath="\(badPayload.path)" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" />
			        </mainView>
			        <subView activeIndex="0" />
			    </Session>
			</NotepadPlus>

			"""
		try write(xml, to: fixture.directory.sessionFile)

		let controller = controller(fixture)
		var reported: [Error] = []
		controller.reportError = { reported.append($0) }
		let restored = await controller.restore(into: fixture.workspace)

		#expect(restored == nil)
		#expect(!reported.isEmpty)
		// The workspace is what it was: one untitled buffer, and no invisible buffer left in the store.
		#expect(fixture.workspace.store.buffers.count == 1)
		#expect(fixture.workspace.store.buffers.first?.isUntitled == true)
		#expect(fixture.workspace.main.buffers.count == 1)
		// Opening the good file now opens the real content, not a phantom (it takes the clean
		// untitled tab's place, VIEW-OPEN-1 step 3).
		let opened = await fixture.workspace.open(url: goodURL)
		#expect(opened?.text == Data("good\n".utf8))
		#expect(fixture.workspace.store.buffers.count == 1)
	}

	// MARK: - 11: no temporary file is followed

	@Test func aSessionWriteNeverTruncatesThroughATemporarySymlink() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root.appendingPathComponent("settings"))
		try directory.createIfNeeded()
		let sentinel = root.appendingPathComponent("sentinel.txt")
		let sentinelBytes = Data("do not touch\n".utf8)
		try sentinelBytes.write(to: sentinel)
		// The predictable name the first implementation used.
		try FileManager.default.createSymbolicLink(
			at: directory.sessionFile.appendingPathExtension("tmp"), withDestinationURL: sentinel)

		let store = SessionStore(directory: directory)
		let session = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/a.txt"
		session.mainViewFiles = [file]
		try store.write(session)

		#expect(try Data(contentsOf: sentinel) == sentinelBytes)
		// No temporary file of ours is left behind. The planted link is not ours and stays.
		let planted = directory.sessionFile.appendingPathExtension("tmp").lastPathComponent
		let leftovers = try FileManager.default.contentsOfDirectory(
			atPath: directory.url.path
		).filter { $0 != planted && $0.contains(".tmp.") }
		#expect(leftovers.isEmpty)
	}

	// MARK: - 12: a close is persisted after it happened

	@Test func aClosedBufferIsNotRestoredAfterACrash() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await open("a.txt", in: fixture)
		let other = try await open("b.txt", in: fixture)
		try edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)
		try controller.writeSession(of: fixture.workspace)

		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .closed)

		// The crash: whatever the last session write recorded is what a relaunch sees.
		let workspace = try TestSupport.workspace(TestDecisions())
		let relaunched = SessionController(directory: fixture.directory)
		_ = await relaunched.restore(into: workspace)
		let names = workspace.store.buffers.compactMap { $0.fileURL?.lastPathComponent }.sorted()
		#expect(names == ["b.txt"])
		#expect(workspace.store.buffers.allSatisfy { !$0.isDirty })
		_ = other
	}

	@Test func aFailedCloseKeepsThePayloadAndTheSessionEntry() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
		let payloadResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(payloadResult.url)

		// The view's only tab, and the fresh buffer that would replace it cannot be made.
		fixture.workspace.store.failsUntitledCreation = true
		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .cancelled)
		fixture.workspace.store.failsUntitledCreation = false

		#expect(FileManager.default.fileExists(atPath: payload.path))
		#expect(buffer.backupFilePath == payload.path)
		#expect(fixture.workspace.tabs(.main).contains(buffer.id))
		let session = try #require(try controller.session.read())
		#expect(session.mainViewFiles.contains { $0.backupFilePath == payload.path })
	}

	// MARK: - 13: FILETIME is bounded and checked

	@Test func fileTimeRejectsValuesOutsideItsRange() throws {
		// A date before 1601-01-01 has no FILETIME.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: -11_644_473_601))
		}
		// A date whose seconds overflow the 100 ns count.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: 1e17))
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: .nan))
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: .infinity))
		}
		// The exact boundary is fine.
		#expect(try NPCSession.fileTime(from: Date(timeIntervalSince1970: -11_644_473_600)) == 0)
	}

	@Test func aHighBitFileTimeCannotBecomeADateButItsHalvesSurvive() throws {
		// FILETIME's high bit is not a Date: the conversion is refused instead of wrapping negative.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.date(fromFileTimeLow: 1, high: 0x8000_0000)
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.date(fromFileTimeLow: 0xFFFF_FFFF, high: 0xFFFF_FFFF)
		}
		// The value itself still round-trips through a session, halves untouched.
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let session = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/a.txt"
		file.originalFileLastModifTimestampLow = 0xFFFF_FFFF
		file.originalFileLastModifTimestampHigh = 0xFFFF_FFFF
		session.mainViewFiles = [file]
		try NPCSession.write(session, toPath: directory.sessionFile.path)
		let read = try NPCSession.readSession(
			atPath: directory.sessionFile.path, backupDirectory: directory.backupDirectory.path,
			allowsNetworkPaths: nil)
		#expect(read.mainViewFiles.first?.originalFileLastModifTimestampLow == 0xFFFF_FFFF)
		#expect(read.mainViewFiles.first?.originalFileLastModifTimestampHigh == 0xFFFF_FFFF)
	}
}

// MARK: - Concurrency helpers

/// Failure messages from workers that run on several threads at once.
private final class ConcurrencyFailures: @unchecked Sendable {
	private let lock = NSLock()
	private var messages: [String] = []

	func add(_ message: String) {
		lock.lock()
		messages.append(message)
		lock.unlock()
	}

	var isEmpty: Bool {
		lock.lock()
		defer { lock.unlock() }
		return messages.isEmpty
	}

	var count: Int {
		lock.lock()
		defer { lock.unlock() }
		return messages.count
	}

	var first: String {
		lock.lock()
		defer { lock.unlock() }
		return messages.first ?? ""
	}
}

/// A small counter a `@Sendable` closure can consume.
private final class ConcurrencyCounter: @unchecked Sendable {
	private let lock = NSLock()
	private var remaining: Int

	init(start: Int) {
		remaining = start
	}

	/// True when the counter still had one, and consumes it.
	func take() -> Bool {
		lock.lock()
		defer { lock.unlock() }
		guard remaining > 0 else { return false }
		remaining -= 1
		return true
	}
}
