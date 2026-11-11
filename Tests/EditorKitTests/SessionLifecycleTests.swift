import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// Restore (VIEW-LAUNCH-1), crash recovery (SES-02), quit (VIEW-QUIT-1) and the interrupted-launch
/// guard (MAC-LAUNCH-1). Every test runs against its own temporary settings root.
@MainActor
struct SessionLifecycleTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Restore (VIEW-LAUNCH-1)

	@Test func launchRestoresBothViewsTheirActiveTabsAndEveryBuffersState() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		controller.settings.enablesSessionSnapshot = false  // a plain session, no payloads

		let a = try await fixture.open("a.cpp", contents: Data("void f() {\nint x = 1;\n}\n".utf8))
		// a.cpp is shown in the main view: its caret, scroll and folds are recorded there.
		let mainEditor = fixture.workspace.pane(.main).editor
		mainEditor.apply(
			EditorViewState(
				caretPosition: 4, anchorPosition: 1, firstVisibleLine: 0, xOffset: 7,
				foldedHeaderLines: [0]))
		fixture.workspace.pane(.main).savePosition(of: a)
		mainEditor.send(Sci.SCI_MARKERADD, wParam: 1, lParam: 20)
		a.setTabState(isPinned: true, isRTL: false, colour: 2)

		// b.txt is moved to the sub view, which becomes the active one.
		let b = try await fixture.open("b.txt")
		await fixture.workspace.moveOrClone(b.id, from: .main, clone: false)
		try controller.writeSession(of: fixture.workspace)

		// Relaunch.
		let (workspace, _, relaunched) = try fixture.relaunch()
		let restored = await relaunched.restore(into: workspace)

		#expect(restored != nil)
		#expect(workspace.main.buffers.count == 1)
		#expect(workspace.sub.buffers.count == 1)
		#expect(workspace.isSubViewVisible)
		let restoredA = try #require(workspace.activeBuffer(.main))
		#expect(restoredA.fileURL?.lastPathComponent == "a.cpp")
		#expect(restoredA.languageName == "cpp")
		let restoredB = try #require(workspace.activeBuffer(.sub))
		#expect(restoredB.fileURL?.lastPathComponent == "b.txt")
		#expect(restoredA.isPinned)
		#expect(restoredA.individualTabColour == 2)
		// The bookmarks are back (marker 20) and the per-view caret, scroll and folds are back.
		let marks = Self.bookmarkedLines(of: restoredA)
		#expect(marks == [1])
		let state = try #require(workspace.store.viewState(for: restoredA, in: .main))
		#expect(state.caretPosition == 4)
		#expect(state.anchorPosition == 1)
		#expect(state.xOffset == 7)
		#expect(state.foldedHeaderLines == [0])
		#expect(!restoredA.isDirty)
	}

	@Test func aBufferWithAPayloadLoadsDirtyUnderItsOriginalNameAndTheFileIsUntouched() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\ntwo\nthree\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try fixture.edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		let (workspace, _, relaunched) = try fixture.relaunch()
		let restored = await relaunched.restore(into: workspace)

		#expect(restored != nil)
		let restoredBuffer = try #require(workspace.activeBuffer)
		#expect(restoredBuffer.fileURL == url)
		#expect(restoredBuffer.name == "a.txt")
		#expect(restoredBuffer.isDirty)
		#expect(restoredBuffer.text == Data("edited\n".utf8))
		#expect(restoredBuffer.backupFilePath != nil)
		// Recovery never writes the original file.
		#expect(try Data(contentsOf: url) == Data("one\ntwo\nthree\n".utf8))
	}

	// MARK: - A restored untitled buffer stays untitled

	@Test func aRestoredUntitledBufferStaysUntitledAndNeedsSaveAs() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let untitled = try await fixture.workspace.newDocument()
		try fixture.workspace.pane(.main).editor.setText(Data("untitled text\n".utf8))
		untitled.setUntitledTabRenamed(true)
		let name = untitled.name
		_ = try controller.snapshot(untitled, of: fixture.workspace)
		try controller.writeSession(of: fixture.workspace)

		for attempt in 1...2 {
			let (workspace, decisions, relaunched) = try fixture.relaunch()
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

	@Test func aRenamedUntitledEntryRestoresAsAnUntitledBufferNamedNotes() async throws {
		let fixture = try SessionFixture()
		let payload = fixture.directory.backupDirectory.appendingPathComponent(
			"Notes@2024-03-01_123456")
		try SessionXML.write("notes text\n", to: payload)
		try SessionXML.write(
			SessionXML.session([SessionXML.file("Notes", payload: payload.path, renamed: true)]),
			to: fixture.directory.sessionFile)

		let controller = fixture.controller()
		let (workspace, decisions, _) = try fixture.relaunch()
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

		let (secondWorkspace, _, second) = try fixture.relaunch()
		_ = await second.restore(into: secondWorkspace)
		let again = try #require(secondWorkspace.activeBuffer)
		#expect(again.isUntitled)
		#expect(again.name == "Notes")
		#expect(again.text == Data("notes text\n".utf8))
	}

	@Test func anUntitledLoadFailureIsPropagatedAndNeverBecomesANamedFile() async throws {
		let fixture = try SessionFixture()
		// A renamed untitled entry whose payload cannot be read.
		let payload = fixture.directory.backupDirectory.appendingPathComponent(
			"Notes@2024-03-01_123456")
		try FileManager.default.createDirectory(at: payload, withIntermediateDirectories: true)
		try SessionXML.write(
			SessionXML.session([SessionXML.file("Notes", payload: payload.path, renamed: true)]),
			to: fixture.directory.sessionFile)

		let controller = fixture.controller()
		var reported: [Error] = []
		controller.reportError = { reported.append($0) }
		let (workspace, _, _) = try fixture.relaunch()
		let restored = await controller.restore(into: workspace)

		#expect(restored == nil)
		#expect(!reported.isEmpty)
		// Nothing was created for it, named or otherwise.
		#expect(workspace.store.buffers.count == 1)
		#expect(workspace.store.buffers.first?.isUntitled == true)
		#expect(workspace.store.buffers.first?.name == "new 1")
	}

	// MARK: - File identity, not a lowercased name

	@Test func restoreUsesFileIdentityAndKeepsACloneShared() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		controller.settings.enablesSessionSnapshot = false

		let upper = try await fixture.open("A.txt", contents: Data("upper\n".utf8))
		let lower = try await fixture.open("a.txt", contents: Data("lower\n".utf8))
		let caseSensitive = !DocumentPath.comparesCaseInsensitively(upper.fileURL!)
		if caseSensitive {
			#expect(upper.fileURL != lower.fileURL)
		}
		// A clone of the upper file in the other view: one buffer, two views.
		await fixture.workspace.activate(upper.id, in: .main)
		await fixture.workspace.cloneActiveToOtherView()
		try controller.writeSession(of: fixture.workspace)

		let (workspace, _, relaunched) = try fixture.relaunch()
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

	// MARK: - A failed restore leaves the live workspace alone

	@Test func aFailedRestoreLeavesAnOpenBufferExactlyAsItWas() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()

		// A is open, modified, read-only, bookmarked and selected.
		let a = try await fixture.open("A.txt", contents: Data("original\n".utf8))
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
		try SessionXML.write(
			SessionXML.session([
				SessionXML.file(a.fileURL!.path),
				SessionXML.file(
					fixture.root.appendingPathComponent("B.txt").path, payload: badPayload.path),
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
		#expect(Self.bookmarkedLines(of: a) == [1])
		#expect(fixture.workspace.pane(.main).editor.readViewState() == viewStateBefore)
		#expect(fixture.workspace.store.references(of: a) == referencesBefore)
		#expect(fixture.workspace.main.buffers == tabsBefore)
		// And no buffer was left behind by the preparation.
		#expect(fixture.workspace.store.buffers.count == 1)
		#expect(fixture.workspace.store.buffers.first === a)
	}

	@Test func aSuccessfulRestoreReplacesAnOpenBufferWithAStoreOwnedDocument() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()

		let a = try await fixture.open("A.txt", contents: Data("on disk\n".utf8))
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

	@Test func aFailedRestoreLeavesNoPhantomBuffers() async throws {
		let fixture = try SessionFixture()
		let goodURL = fixture.root.appendingPathComponent("good.txt")
		try Data("good\n".utf8).write(to: goodURL)
		// The second entry's payload is a directory: it cannot be read.
		let badPayload = fixture.directory.backupDirectory.appendingPathComponent("bad.txt@2024-01-01_000000")
		try FileManager.default.createDirectory(at: badPayload, withIntermediateDirectories: true)

		try SessionXML.write(
			SessionXML.session([
				SessionXML.file(goodURL.path),
				SessionXML.file(
					fixture.root.appendingPathComponent("bad.txt").path, payload: badPayload.path),
			]),
			to: fixture.directory.sessionFile)

		let controller = fixture.controller()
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

	// MARK: - Crash recovery (SES-02, VIEW-LAUNCH-1)

	@Test func aCrashAfterTwoSnapshotsComesBackWithBothEdits() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)

		let first = try await fixture.open("first.txt")
		let second = try await fixture.open("second.txt")
		try fixture.edit(first, "first edited\n")
		_ = try controller.snapshot(first, of: fixture.workspace)
		try fixture.edit(second, "second edited\n")
		_ = try controller.snapshot(second, of: fixture.workspace)
		let firstFile = try #require(first.fileURL)
		let secondFile = try #require(second.fileURL)
		let firstOriginal = try Data(contentsOf: firstFile)
		let secondOriginal = try Data(contentsOf: secondFile)

		// The crash: the workspace and its controller simply go away, with no quit and no write.
		let (workspace, _, relaunched) = try fixture.relaunch()
		let restored = await relaunched.restore(into: workspace)

		#expect(restored != nil)
		#expect(workspace.main.buffers.count == 2)
		let texts = workspace.store.buffers.map { String(decoding: $0.text, as: UTF8.self) }.sorted()
		#expect(texts == ["first edited\n", "second edited\n"])
		#expect(workspace.store.buffers.allSatisfy { $0.isDirty })
		#expect(try Data(contentsOf: firstFile) == firstOriginal)
		#expect(try Data(contentsOf: secondFile) == secondOriginal)
	}

	@Test func aFileChangedSinceTheSnapshotAsksTheReloadQuestionAndNoKeepsTheEdits() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try fixture.edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		// Another program writes the file after the snapshot.
		try Data("changed elsewhere\n".utf8).write(to: url)

		let (workspace, decisions, relaunched) = try fixture.relaunch()
		decisions.reloadAnswer = false  // No: keep the edits
		let restored = await relaunched.restore(into: workspace)

		#expect(restored != nil)
		#expect(decisions.reloadCalls.count == 1)
		let restoredBuffer = try #require(workspace.activeBuffer)
		#expect(restoredBuffer.isDirty)
		#expect(restoredBuffer.text == Data("edited\n".utf8))
		// The answer was No, so the disk file stays as the other program left it.
		#expect(try Data(contentsOf: url) == Data("changed elsewhere\n".utf8))
	}

	@Test func aFileUnchangedSinceTheSnapshotAsksNothing() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try fixture.edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		let (workspace, decisions, relaunched) = try fixture.relaunch()
		_ = await relaunched.restore(into: workspace)

		#expect(decisions.reloadCalls.isEmpty)
		#expect(try #require(workspace.activeBuffer).isDirty)
	}

	// MARK: - Quit (VIEW-QUIT-1)

	@Test func aDirtyBufferWithAPayloadIsNotAskedAboutAtQuit() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		var asked = 0
		let mayQuit = await QuitPlan.shouldTerminate(
			buffers: [buffer], isSnapshotMode: true,
			payloadExists: { $0.backupFilePath.map { FileManager.default.fileExists(atPath: $0) } ?? false },
			askSave: { _ in
				asked += 1
				return .cancel
			},
			askBackupMissing: { _ in
				asked += 1
				return .cancel
			},
			save: { _ in true })

		#expect(mayQuit)
		#expect(asked == 0)
	}

	@Test func aDeletedPayloadAsksTheBackupQuestionAtQuit() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let payloadResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		try FileManager.default.removeItem(at: payload)

		var questions: [Buffer] = []
		var saved: [Buffer] = []
		let mayQuit = await QuitPlan.shouldTerminate(
			buffers: [buffer], isSnapshotMode: true,
			payloadExists: { $0.backupFilePath.map { FileManager.default.fileExists(atPath: $0) } ?? false },
			askSave: { _ in .cancel },
			askBackupMissing: { buffer in
				questions.append(buffer)
				return .save
			},
			save: { buffer in
				saved.append(buffer)
				return true
			})

		#expect(mayQuit)
		#expect(questions.count == 1)
		#expect(saved.count == 1)
	}

	@Test func withSnapshotOffEveryDirtyBufferIsAskedAbout() async throws {
		let fixture = try SessionFixture()
		let first = try await fixture.open("first.txt")
		let second = try await fixture.open("second.txt")
		try fixture.edit(first, "first edited\n")
		try fixture.edit(second, "second edited\n")

		var questions: [Buffer] = []
		let mayQuit = await QuitPlan.shouldTerminate(
			buffers: [first, second], isSnapshotMode: false,
			payloadExists: { _ in true },
			askSave: { buffer in
				questions.append(buffer)
				return .discard
			},
			askBackupMissing: { _ in .cancel },
			save: { _ in true })

		#expect(mayQuit)
		#expect(questions.count == 2)
	}

	@Test func cancelAtQuitKeepsTheAppRunningAndWritesNoSession() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")

		let mayQuit = await QuitPlan.shouldTerminate(
			buffers: [buffer], isSnapshotMode: false, payloadExists: { _ in false },
			askSave: { _ in .cancel }, askBackupMissing: { _ in .cancel }, save: { _ in true })

		#expect(!mayQuit)
		#expect(!FileManager.default.fileExists(atPath: fixture.directory.sessionFile.path))
		_ = controller
	}

	@Test func nosessionLeavesSessionXMLAndEveryPayloadByteIdentical() async throws {
		let fixture = try SessionFixture()
		let controller = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let payloadResult = try controller.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		let sessionBefore = try Data(contentsOf: fixture.directory.sessionFile)
		let payloadBefore = try Data(contentsOf: payload)

		// `-nosession`: this run behaves as if nothing remembers the session.
		var settings = SessionSettings()
		settings.disablesSessionForThisRun = true
		let forgetful = SessionController(directory: fixture.directory, settings: settings)
		#expect(!forgetful.settings.isSnapshotMode)
		#expect(!forgetful.settings.writesSession)
		#expect(try forgetful.snapshot(buffer, of: fixture.workspace) == .nothing)
		#expect(try Data(contentsOf: fixture.directory.sessionFile) == sessionBefore)
		#expect(try Data(contentsOf: payload) == payloadBefore)
	}

	// MARK: - MAC-LAUNCH-1

	@Test func anInterruptedLaunchAsksBeforeReopening() async throws {
		let fixture = try SessionFixture()
		let launchController = fixture.controller()
		// A previous launch left its marker behind.
		try Data().write(to: fixture.directory.launchingMarker)

		var asked = 0
		let reopens = await launchController.shouldReopenDocuments(shiftHeld: false) { interrupted in
			asked += 1
			#expect(interrupted)
			return false
		}
		#expect(asked == 1)
		#expect(!reopens)
		// "Don't Reopen Documents" makes the run behave as -nosession.
		#expect(launchController.settings.disablesSessionForThisRun)

		// Shift at launch skips reopening without asking (STARTUP_BYPASS_MAIN).
		let quiet = fixture.controller()
		let shiftReopens = await quiet.shouldReopenDocuments(shiftHeld: true) { _ in
			asked += 1
			return true
		}
		#expect(!shiftReopens)
		#expect(asked == 1)
		#expect(quiet.settings.disablesSessionForThisRun)
	}

	@Test func decliningToReopenLeavesTheSessionAndEveryPayloadUntouched() async throws {
		let fixture = try SessionFixture()
		let launchController = fixture.controller()
		let buffer = try await fixture.open("a.txt")
		try fixture.edit(buffer, "edited\n")
		let payloadResult = try launchController.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		try launchController.writeSession(of: fixture.workspace)
		let sessionBefore = try Data(contentsOf: fixture.directory.sessionFile)
		let payloadBefore = try Data(contentsOf: payload)

		// The marker a crashed launch left, then a launch that declines to reopen.
		try Data().write(to: fixture.directory.launchingMarker)
		let (workspace, _, relaunched) = try fixture.relaunch()
		let reopened = await relaunched.shouldReopenDocuments(shiftHeld: false) { _ in false }
		#expect(!reopened)
		let restored = await relaunched.restore(into: workspace)
		#expect(restored == nil)
		// The workspace keeps its own fresh untitled buffer; nothing from the session came back.
		#expect(workspace.main.buffers.count == 1)
		#expect(workspace.activeBuffer?.isUntitled == true)
		// A quit writes nothing either.
		try relaunched.finishQuit(writingSessionOf: workspace)
		#expect(try Data(contentsOf: fixture.directory.sessionFile) == sessionBefore)
		#expect(try Data(contentsOf: payload) == payloadBefore)
	}

	@Test func aNormalLaunchCreatesAndRemovesTheMarker() async throws {
		let fixture = try SessionFixture()
		let launchController = fixture.controller()
		try launchController.prepareDirectories()

		try launchController.beginLaunch()
		#expect(FileManager.default.fileExists(atPath: fixture.directory.launchingMarker.path))
		_ = await launchController.restore(into: try TestSupport.workspace(TestDecisions()))
		#expect(!FileManager.default.fileExists(atPath: fixture.directory.launchingMarker.path))
	}

	// MARK: - Helpers

	private static func bookmarkedLines(of buffer: Buffer) -> [Int] {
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
}
