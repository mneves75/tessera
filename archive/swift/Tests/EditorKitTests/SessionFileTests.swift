import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// What the app does with the snapshot payloads and the session's close hooks: SES-SNAP-1,
/// VIEW-SNAP-1's three moments, VIEW-CLOSE-1 step 3, capture (VIEW-QUIT-1 step 2), the settings and
/// the settings directory.
@MainActor
struct SessionFileTests {
	init() {
		_ = NSApplication.shared
	}

	private func contents(_ url: URL) -> Data? {
		try? Data(contentsOf: url)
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
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		// One moment, so every payload name is predictable.
		let date = Date(timeIntervalSince1970: 1_709_307_296)
		controller.snapshots.now = { date }

		let text = "café\n"
		// UTF-8 without BOM: the document's own bytes, copied as they are.
		let plain = try await fixture.open("plain.txt", contents: Data(text.utf8))
		try fixture.edit(plain, text)
		let plainResult = try controller.snapshot(plain, of: fixture.workspace)
		let plainPath = try #require(plainResult.url)
		#expect(contents(plainPath) == Data(text.utf8))

		// UTF-8 with BOM.
		let bom = try await fixture.open(
			"bom.txt", contents: Data([0xEF, 0xBB, 0xBF]) + Data(text.utf8))
		try fixture.edit(bom, text)
		let bomResult = try controller.snapshot(bom, of: fixture.workspace)
		let bomPath = try #require(bomResult.url)
		#expect(contents(bomPath) == Data([0xEF, 0xBB, 0xBF]) + Data(text.utf8))

		// UTF-16 little endian with BOM.
		var utf16 = Data([0xFF, 0xFE])
		for unit in text.utf16 {
			utf16.append(UInt8(unit & 0xFF))
			utf16.append(UInt8(unit >> 8))
		}
		let wide = try await fixture.open("wide.txt", contents: utf16)
		try fixture.edit(wide, text)
		let wideResult = try controller.snapshot(wide, of: fixture.workspace)
		let widePath = try #require(wideResult.url)
		#expect(contents(widePath) == utf16)

		// A 1252 buffer: UTF-8 without BOM written back in its code page (Buffer.cpp:1370-1384).
		let ansi = try await fixture.open(
			"ansi.txt", contents: Data(text.utf8), codePage: 1252)
		try fixture.edit(ansi, text)
		let ansiResult = try controller.snapshot(ansi, of: fixture.workspace)
		let ansiPath = try #require(ansiResult.url)
		#expect(contents(ansiPath) == Data([0x63, 0x61, 0x66, 0xE9, 0x0A]))
	}

	// MARK: - The three moments (VIEW-SNAP-1)

	@Test func onlyTheActiveBufferIsSnapshottedOnTheTimerMoment() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let first = try await fixture.open("first.txt")
		let second = try await fixture.open("second.txt")
		try fixture.edit(first, "first edited\n")
		try fixture.edit(second, "second edited\n")
		try await fixture.workspace.activate(first.id, in: .main)
		#expect(fixture.workspace.activeBuffer === first)

		try controller.snapshotActiveBuffer(of: fixture.workspace)

		#expect(first.backupFilePath != nil)
		#expect(second.backupFilePath == nil)
		#expect(fixture.payloads().count == 1)
	}

	@Test func switchingTabsSnapshotsTheOutgoingBuffer() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let first = try await fixture.open("first.txt")
		let second = try await fixture.open("second.txt")
		try fixture.edit(first, "first edited\n")
		try fixture.edit(second, "second edited\n")
		try await fixture.workspace.activate(first.id, in: .main)

		// Activating the other tab snapshots the one being left (Notepad_plus.cpp:5265-5270). The
		// buffer left on the way in was snapshotted then, and is not written again.
		let secondPayload = try #require(second.backupFilePath)
		#expect(first.backupFilePath == nil)
		await fixture.workspace.activate(second.id, in: .main)

		#expect(first.backupFilePath != nil)
		#expect(second.backupFilePath == secondPayload)
		#expect(fixture.payloads().count == 2)
	}

	@Test func anUnchangedDirtyBufferIsNotWrittenAgain() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let firstResult = try controller.snapshot(buffer, of: fixture.workspace)
		let first = try #require(firstResult.url)
		let firstWrite = try FileManager.default.attributesOfItem(atPath: first.path)[.modificationDate] as? Date

		// Dirty but unchanged since the last snapshot: nothing is written (Buffer.cpp:1409-1413).
		let again = try controller.snapshot(buffer, of: fixture.workspace)
		#expect(again.url == nil)
		let secondWrite = try FileManager.default.attributesOfItem(atPath: first.path)[.modificationDate] as? Date
		#expect(firstWrite == secondWrite)

		// One more edit writes the same payload again.
		try fixture.edit(buffer, "edited twice\n")
		let thirdResult = try controller.snapshot(buffer, of: fixture.workspace)
		let third = try #require(thirdResult.url)
		#expect(third == first)
		#expect(contents(first) == Data("edited twice\n".utf8))
	}

	@Test func savingABufferDeletesItsPayloadAtTheNextSnapshotMoment() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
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
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		buffer.markLargeFileForTesting()
		try fixture.edit(buffer, "edited\n")
		let result = try controller.snapshot(buffer, of: fixture.workspace)
		#expect(result.url == nil)
		#expect(fixture.payloads().isEmpty)
	}

	@Test func aSnapshotRewritesSessionXMLSoACrashStillFindsThePayload() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)

		let stored = try controller.session.read()
		let session = try #require(stored)
		let entry = try #require(session.mainViewFiles.first)
		#expect(entry.backupFilePath == payload.path)
		#expect(entry.fileName == fixture.root.appendingPathComponent("a.txt").path)
	}

	// MARK: - A failed session write is retried (SES-WRITE-1)

	@Test func aFailedSessionWriteIsRetriedAtTheNextSnapshotMoment() async throws {
		let fixture = try SessionFixture()
		let failures = ConcurrencyCounter(start: 1)
		var operations = SessionFileOperations.system
		let realWrite = operations.write
		operations.write = { session, url in
			if failures.take() {
				throw SessionStoreError.writeFailed("injected")
			}
			try realWrite(session, url)
		}
		let controller = fixture.controller(operations: operations)
		var reported: [Error] = []
		controller.reportError = { reported.append($0) }

		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		// The first snapshot writes the payload, then fails to publish it in session.xml.
		#expect(throws: (any Error).self) { try controller.snapshot(buffer, of: fixture.workspace) }
		#expect(!FileManager.default.fileExists(atPath: fixture.directory.sessionFile.path))
		#expect(reported.count == 1)

		// The next moment has nothing new to write, and still publishes the payload.
		_ = try controller.snapshot(buffer, of: fixture.workspace)
		let published = try #require(try controller.session.read())
		#expect(published.mainViewFiles.first?.backupFilePath == buffer.backupFilePath)

		// A crash now recovers the edits.
		let (workspace, _, relaunched) = try fixture.relaunch()
		_ = await relaunched.restore(into: workspace)
		#expect(workspace.activeBuffer?.text == Data("edited\n".utf8))
	}

	// MARK: - SES-EX-1: two payloads for two files with one basename

	@Test func twoBuffersWithOneBasenameGetDistinctPayloadsAndBothRestore() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let instant = Date(timeIntervalSince1970: 1_709_307_296)
		controller.snapshots.now = { instant }

		let first = try await fixture.open("one/report.txt", contents: Data("first\n".utf8))
		try fixture.edit(first, "first edited\n")
		let second = try await fixture.open("two/report.txt", contents: Data("second\n".utf8))
		try fixture.edit(second, "second edited\n")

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
		let (workspace, _, relaunched) = try fixture.relaunch()
		_ = await relaunched.restore(into: workspace)
		let texts = workspace.store.buffers.map { String(decoding: $0.text, as: UTF8.self) }.sorted()
		#expect(texts == ["first edited\n", "second edited\n"])
		#expect(try Data(contentsOf: try #require(first.fileURL)) == firstOriginal)
		#expect(try Data(contentsOf: try #require(second.fileURL)) == secondOriginal)
	}

	// MARK: - Closing (VIEW-CLOSE-1 step 3)

	@Test func closingACloneKeepsThePayloadAndTheLastCloseDeletesIt() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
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
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let snapshotResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(snapshotResult.url)

		// Snapshot mode off: no payload is deleted on close (VIEW-CLOSE-1 step 3 is snapshot mode's).
		controller.settings.enablesSessionSnapshot = false
		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .closed)
		#expect(FileManager.default.fileExists(atPath: payload.path))
	}

	// MARK: - Membership is published after every committed close

	@Test func aClosedBufferIsNotRestoredAfterACrash() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await fixture.open("a.txt")
		let other = try await fixture.open("b.txt")
		try fixture.edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)
		try controller.writeSession(of: fixture.workspace)

		fixture.decisions.saveBeforeCloseAnswer = .discard
		#expect(await fixture.workspace.close(buffer.id, in: .main) == .closed)

		// The crash: whatever the last session write recorded is what a relaunch sees.
		let (workspace, _, relaunched) = try fixture.relaunch()
		_ = await relaunched.restore(into: workspace)
		let names = workspace.store.buffers.compactMap { $0.fileURL?.lastPathComponent }.sorted()
		#expect(names == ["b.txt"])
		#expect(workspace.store.buffers.allSatisfy { !$0.isDirty })
		_ = other
	}

	@Test func aFailedCloseKeepsThePayloadAndTheSessionEntry() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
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

	@Test func closingACleanBufferRemovesItFromThePersistedSession() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await fixture.open("A.txt")
		let b = try await fixture.open("B.txt")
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
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await fixture.open("A.txt")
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
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)
		let a = try await fixture.open("A.txt")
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

	// MARK: - Capture (VIEW-QUIT-1 step 2)

	@Test func captureRecordsBothViewsAndEverythingABufferRemembers() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let a = try await fixture.open(
			"a.cpp", contents: Data("void f() {\nint x = 1;\n}\n".utf8))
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

	@Test func captureKeepsNonDefaultScrollAndMapMetadata() async throws {
		let fixture = try SessionFixture()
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
		try SessionXML.write(xml, to: fixture.directory.sessionFile)

		let controller = fixture.controller()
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

	@Test func captureKeepsTheFileBrowserBlockOfThePreviousSession() throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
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

	// MARK: - Directories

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

	private static func mode(_ path: String) throws -> mode_t {
		var info = stat()
		try #require(lstat(path, &info) == 0)
		return info.st_mode & 0o7777
	}

	/// SEC-16 (hardening K8): the folder that holds document text, `backup/`, is 0700 and every file
	/// in it 0600, whatever the umask and whatever mode an earlier run left the folder with: the
	/// payload, its temporary file while it holds the bytes, and a payload published where no
	/// reservation was.
	@Test func snapshotTextIsPrivateAtRestWhateverTheFolderWasBefore() async throws {
		let fixture = try SessionFixture()
		let backup = fixture.directory.backupDirectory
		try #require(chmod(backup.path, 0o755) == 0)
		let controller = fixture.controller()
		#expect(try Self.mode(backup.path) == 0o700)

		var stagedModes: [mode_t] = []
		controller.snapshots.syncFile = { file in
			stagedModes.append(try Self.mode(file.path))
			try SnapshotStore.fsyncFile(file)
		}
		let buffer = try await fixture.open("doc.txt")
		try fixture.edit(buffer, "secret\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		let payload = try #require(buffer.backupFilePath)
		#expect(stagedModes == [0o600])
		#expect(try Self.mode(payload) == 0o600)

		let unreserved = backup.appendingPathComponent("unreserved.txt@2026-01-01_000000")
		try SnapshotStore.writeAtomically(Data("secret\n".utf8), to: unreserved)
		#expect(try Self.mode(unreserved.path) == 0o600)
		#expect(try Self.mode(backup.path) == 0o700)
	}

	/// A buffer that already has a payload path keeps snapshotting when `backup/` is gone mid-session:
	/// the folder comes back, 0700, and the payload 0600.
	@Test func aBackupFolderRemovedMidSessionComesBackPrivate() async throws {
		let fixture = try SessionFixture()
		let backup = fixture.directory.backupDirectory
		let controller = fixture.controller()
		let buffer = try await fixture.open("doc.txt")
		try fixture.edit(buffer, "first\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(buffer.backupFilePath)
		try FileManager.default.removeItem(at: backup)

		try fixture.edit(buffer, "second\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		#expect(buffer.backupFilePath == payload)
		#expect(try Data(contentsOf: URL(fileURLWithPath: payload)) == Data("second\n".utf8))
		#expect(try Self.mode(payload) == 0o600)
		#expect(try Self.mode(backup.path) == 0o700)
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
