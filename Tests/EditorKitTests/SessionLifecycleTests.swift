import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// Launch (VIEW-LAUNCH-1), crash recovery, quit (VIEW-QUIT-1) and the interrupted-launch guard
/// (MAC-LAUNCH-1). Every test runs against a temporary settings root.
@MainActor
struct SessionLifecycleTests {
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
		let directory = SettingsDirectory(
			url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		let decisions = TestDecisions()
		return Fixture(
			root: root, directory: directory,
			workspace: try TestSupport.workspace(decisions), decisions: decisions)
	}

	/// A second launch over the same settings root: a fresh workspace and controller, as the app has
	/// after it is started again.
	private func relaunch(_ fixture: Fixture) throws -> (Workspace, TestDecisions, SessionController) {
		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let controller = SessionController(directory: fixture.directory)
		try controller.prepareDirectories()
		return (workspace, decisions, controller)
	}

	private func controller(_ fixture: Fixture, settings: SessionSettings = SessionSettings()) -> SessionController {
		let controller = SessionController(directory: fixture.directory, settings: settings)
		try? controller.prepareDirectories()
		return controller
	}

	private func open(
		_ name: String, in fixture: Fixture, contents: String = "one\ntwo\nthree\n"
	) async throws -> Buffer {
		let url = fixture.root.appendingPathComponent(name)
		try Data(contents.utf8).write(to: url)
		let opened = await fixture.workspace.open(url: url)
		return try #require(opened)
	}

	private func edit(_ buffer: Buffer, _ text: String) throws {
		try buffer.editor.setText(Data(text.utf8))
	}

	// MARK: - Restore (VIEW-LAUNCH-1)

	@Test func launchRestoresBothViewsTheirActiveTabsAndEveryBuffersState() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		controller.settings.enablesSessionSnapshot = false  // a plain session, no payloads

		let a = try await open("a.cpp", in: fixture, contents: "void f() {\nint x = 1;\n}\n")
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
		let b = try await open("b.txt", in: fixture)
		await fixture.workspace.moveOrClone(b.id, from: .main, clone: false)
		try controller.writeSession(of: fixture.workspace)

		// Relaunch.
		let (workspace, _, relaunched) = try relaunch(fixture)
		let restored = await relaunched.restore(into: workspace)

		#expect(restored != nil)
		#expect(workspace.main.buffers.count == 1)
		#expect(workspace.sub.buffers.count == 1)
		#expect(workspace.isSubViewVisible)
		let restoredA = try #require(workspace.activeBuffer(.main))
		#expect(restoredA.fileURL?.lastPathComponent == "a.cpp")
		#expect(restoredA.languageName == "C++")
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\ntwo\nthree\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		let (workspace, _, relaunched) = try relaunch(fixture)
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

	// MARK: - Crash recovery (SES-02, VIEW-LAUNCH-1)

	@Test func aCrashAfterTwoSnapshotsComesBackWithBothEdits() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		fixture.workspace.sessionHooks = controller.hooks(of: fixture.workspace)

		let first = try await open("first.txt", in: fixture)
		let second = try await open("second.txt", in: fixture)
		try edit(first, "first edited\n")
		_ = try controller.snapshot(first, of: fixture.workspace)
		try edit(second, "second edited\n")
		_ = try controller.snapshot(second, of: fixture.workspace)
		let firstFile = try #require(first.fileURL)
		let secondFile = try #require(second.fileURL)
		let firstOriginal = try Data(contentsOf: firstFile)
		let secondOriginal = try Data(contentsOf: secondFile)

		// The crash: the workspace and its controller simply go away, with no quit and no write.
		let (workspace, _, relaunched) = try relaunch(fixture)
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		// Another program writes the file after the snapshot.
		try Data("changed elsewhere\n".utf8).write(to: url)

		let (workspace, decisions, relaunched) = try relaunch(fixture)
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let url = fixture.root.appendingPathComponent("a.txt")
		try Data("one\n".utf8).write(to: url)
		let buffer = try #require(await fixture.workspace.open(url: url))
		try edit(buffer, "edited\n")
		_ = try controller.snapshot(buffer, of: fixture.workspace)

		let (workspace, decisions, relaunched) = try relaunch(fixture)
		_ = await relaunched.restore(into: workspace)

		#expect(decisions.reloadCalls.isEmpty)
		#expect(try #require(workspace.activeBuffer).isDirty)
	}

	// MARK: - Quit (VIEW-QUIT-1)

	@Test func aDirtyBufferWithAPayloadIsNotAskedAboutAtQuit() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let first = try await open("first.txt", in: fixture)
		let second = try await open("second.txt", in: fixture)
		try edit(first, "first edited\n")
		try edit(second, "second edited\n")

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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")

		let mayQuit = await QuitPlan.shouldTerminate(
			buffers: [buffer], isSnapshotMode: false, payloadExists: { _ in false },
			askSave: { _ in .cancel }, askBackupMissing: { _ in .cancel }, save: { _ in true })

		#expect(!mayQuit)
		#expect(!FileManager.default.fileExists(atPath: fixture.directory.sessionFile.path))
		_ = controller
	}

	@Test func nosessionLeavesSessionXMLAndEveryPayloadByteIdentical() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let launchController = controller(fixture)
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
		let quiet = controller(fixture)
		let shiftReopens = await quiet.shouldReopenDocuments(shiftHeld: true) { _ in
			asked += 1
			return true
		}
		#expect(!shiftReopens)
		#expect(asked == 1)
		#expect(quiet.settings.disablesSessionForThisRun)
	}

	@Test func decliningToReopenLeavesTheSessionAndEveryPayloadUntouched() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let launchController = controller(fixture)
		let buffer = try await open("a.txt", in: fixture)
		try edit(buffer, "edited\n")
		let payloadResult = try launchController.snapshot(buffer, of: fixture.workspace)
		let payload = try #require(payloadResult.url)
		try launchController.writeSession(of: fixture.workspace)
		let sessionBefore = try Data(contentsOf: fixture.directory.sessionFile)
		let payloadBefore = try Data(contentsOf: payload)

		// The marker a crashed launch left, then a launch that declines to reopen.
		try Data().write(to: fixture.directory.launchingMarker)
		let (workspace, _, relaunched) = try relaunch(fixture)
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
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let launchController = controller(fixture)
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
