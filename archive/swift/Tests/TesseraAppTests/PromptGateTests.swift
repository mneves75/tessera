import AppKit
import Foundation
import Testing

@testable import EditorKit
@testable import Tessera

/// The prompt gate as the app really uses it.
///
/// The rules live in `EditorKit`, but the paths that can ask something are the app's: Reload from
/// Disk, the Encoding menu, Save As, the Copy As and Open panels, and the quit. These tests drive
/// those command methods, suspend their provider in the middle of an answer, and check that the
/// workspace is refused to everything else meanwhile.
@MainActor
struct PromptGateTests {
	init() {
		_ = NSApplication.shared
	}

	/// A box so a suspended provider can reach the model that is asking it.
	@MainActor
	final class ModelBox {
		var app: AppModel?
		var workspace: Workspace?
		var other: Buffer?
	}

	/// What the panels were asked to show, so a test can tell a refused command from a shown panel.
	@MainActor
	final class PanelLog {
		var opens = 0
		var saves = 0
	}

	private func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraAppTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	@discardableResult
	private func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}

	/// The answers the workspace asks for: nothing is saved, nothing is created, errors are recorded.
	/// `saving` makes the Save command really write the buffer, which is how the tests tell a refused
	/// save from an executed one.
	private func decliningDecisions(saving: Bool = false) -> WorkspaceDecisions {
		WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { buffer in
				if saving {
					try buffer.save()
				}
				return true
			},
			reloadModified: { _ in false },
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { _ in })
	}

	/// Panels that answer nothing, so no AppKit dialog appears in a test.
	private func cancellingPanels(_ log: PanelLog, whileShowing: @escaping @MainActor () async -> Void)
		-> AppPanels
	{
		AppPanels(
			open: { _ in
				log.opens += 1
				await whileShowing()
				return []
			},
			save: { _, _ in
				log.saves += 1
				return nil
			})
	}

	// MARK: - Reload from Disk

	@Test func aReloadQuestionOwnsTheWorkspaceUntilItIsAnswered() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write("one\n", to: "reload-gate-a.txt", in: directory)
		let second = try write("two\n", to: "reload-gate-b.txt", in: directory)

		let box = ModelBox()
		let log = PanelLog()
		var observed: [String] = []
		let prompts = BufferPrompts(
			saveCurrentModification: { true },
			loseUndoAbility: { true },
			reloadLosingChanges: { [weak box] in
				guard let box, let workspace = box.workspace, let app = box.app,
					let edited = workspace.activeBuffer, let other = box.other
				else {
					return false
				}
				observed.append("asking=\(workspace.isAsking)")
				// Every real command is refused while the answer is pending.
				observed.append("close=\(await workspace.closeActive())")
				observed.append("open=\(await workspace.open(url: second) == nil)")
				observed.append("save=\(await app.saveActive())")
				observed.append("saveAs=\(await app.saveAsActive())")
				await app.saveCopyAsActive()
				await app.openFromPanel()
				await workspace.moveOrClone(other.id, from: .main, clone: true)
				observed.append("moved=\(workspace.tabs(.sub).contains(other.id))")
				observed.append("new=\((try? await workspace.newDocument()) == nil)")
				observed.append("quit=\(app.beginQuit() == nil)")
				// A synchronous command is refused too.
				let eol = edited.eol
				app.convertActiveEOL(to: eol == .unix ? .windows : .unix)
				observed.append("eol=\(edited.eol == eol)")
				return false
			},
			save: { _ in true })
		let app = AppModel(
			decisions: decliningDecisions(), prompts: prompts,
			panels: cancellingPanels(log) {
				observed.append("panel-shown")
			}, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		let edited = try #require(await workspace.open(url: first))
		let other = try #require(await workspace.open(url: second))
		box.other = other
		await workspace.activate(edited.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(edited.isDirty)

		await app.reloadActiveFromDisk()

		#expect(
			observed == [
				"asking=true", "close=cancelled", "open=true", "save=false", "saveAs=false",
				"moved=false", "new=true", "quit=true", "eol=true",
			])
		// The panels were never shown: their commands were refused, not deferred.
		#expect(log.opens == 0)
		#expect(log.saves == 0)
		#expect(!workspace.isAsking)
		// The answer was No: the edits stay, and the file was not re-read.
		#expect(edited.text == Data("edited\n".utf8))
		#expect(edited.isDirty)
	}

	// MARK: - Save bound to the opened file (VIEW-EXT-1's safety addition)

	/// The app's one save path (menus, close and quit questions, encoding prompts) turns a save that
	/// found its file replaced into VIEW-EXT-1's reload question, asked inside the save's gate, and
	/// reports the save as not done.
	@Test func aSaveThatFindsItsFileReplacedAsksTheReloadQuestionInsideTheGate() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("opened\n", to: "bound.txt", in: directory)
		let unrelated = try write("private\n", to: "unrelated.txt", in: directory)

		let box = ModelBox()
		var reloadAsks: [Bool] = []
		var errors: [Error] = []
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true },
			reloadModified: { [weak box] _ in
				reloadAsks.append(box?.workspace?.isAsking ?? false)
				return false
			},
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { errors.append($0) })
		let app = AppModel(
			decisions: decisions, panels: cancellingPanels(PanelLog()) {},
			modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.workspace = workspace

		let buffer = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		try FileManager.default.removeItem(at: document)
		try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)

		let saved = try await workspace.withPromptGate { try await app.save(buffer) }

		#expect(!saved)
		#expect(reloadAsks == [true])
		#expect(errors.isEmpty)
		#expect(try Data(contentsOf: unrelated) == Data("private\n".utf8))
		#expect(buffer.isDirty)
		#expect(!workspace.isAsking)
	}

	/// Hardening K8, H-14: a save whose undone swap took out a file that is not its own (the path
	/// changed twice) keeps that file aside and names it. The path holds another file now, so the
	/// user is asked VIEW-EXT-1's question inside the save's gate, as for any change a save finds,
	/// and the error naming the kept file still reaches the error report.
	@Test func aSaveThatKeepsAFileAsideAlsoAsksTheReloadQuestion() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("opened\n", to: "bound.txt", in: directory)
		let aside = directory.appendingPathComponent("bound.aside")
		let mineAside = directory.appendingPathComponent("mine.aside")

		let box = ModelBox()
		var reloadAsks: [Bool] = []
		var errors: [Error] = []
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { [weak box] buffer in try await box?.app?.save(buffer) ?? false },
			reloadModified: { [weak box] _ in
				reloadAsks.append(box?.workspace?.isAsking ?? false)
				return false
			},
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { errors.append($0) })
		let app = AppModel(
			decisions: decisions, panels: cancellingPanels(PanelLog()) {},
			modelsDirectory: SnapshotTests.modelsDirectory)
		box.app = app
		let workspace = try #require(app.workspace)
		box.workspace = workspace

		let buffer = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		workspace.store.ioStep = { step in
			switch step {
			case .swap:
				try #require(rename(document.path, aside.path) == 0)
				let racer = try self.write("theirs\n", to: "racer.new", in: directory)
				try #require(rename(racer.path, document.path) == 0)
			case .undoing:
				try #require(rename(document.path, mineAside.path) == 0)
				try #require(rename(aside.path, document.path) == 0)
			default:
				break
			}
		}

		#expect(await workspace.saveActive() == false)

		#expect(reloadAsks == [true])
		#expect(errors.count == 1)
		guard case let .fileChangedOnDiskKeptAside(path, keptAt)? = errors.first as? DocumentIOError else {
			Issue.record("expected the kept-aside error, got \(errors)")
			return
		}
		#expect(path == document.path)
		#expect(try Data(contentsOf: URL(fileURLWithPath: keptAt)) == Data("opened\n".utf8))
		#expect(try Data(contentsOf: document) == Data("theirs\n".utf8))
		#expect(buffer.isDirty)
		#expect(!workspace.isAsking)
	}

	/// Hardening K7, finding 5: the destination the Save As and Save a Copy As panels approved is
	/// bound when the panel returns. A racer who renames another file over it before the write gets
	/// their file back untouched, and the app reports a failed save without asking anything.
	@Test(arguments: [false, true])
	func aDestinationSwappedAfterThePanelApprovedItIsNotWritten(copy: Bool) async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("opened\n", to: "source.txt", in: directory)
		let destination = try write("approved\n", to: "destination.txt", in: directory)

		var errors: [Error] = []
		var reloadAsks = 0
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true },
			reloadModified: { _ in
				reloadAsks += 1
				return false
			},
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { errors.append($0) })
		let app = AppModel(
			decisions: decisions,
			panels: AppPanels(open: { _ in [] }, save: { _, _ in destination }),
			modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		workspace.store.ioStep = { step in
			guard step == .resolving else { return }
			let racer = try self.write("theirs\n", to: "racer.new", in: directory)
			try #require(rename(racer.path, destination.path) == 0)
		}

		if copy {
			await app.saveCopyAsActive()
		} else {
			#expect(await app.saveAsActive() == false)
		}

		#expect(try Data(contentsOf: destination) == Data("theirs\n".utf8))
		#expect(errors.map { $0 as? DocumentIOError } == [.fileChangedOnDisk(path: destination.path)])
		#expect(reloadAsks == 0)
		#expect(buffer.isDirty)
		#expect(buffer.fileURL == document.standardizedFileURL)
		#expect(!workspace.isAsking)
	}

	/// Hardening K7.1, F4: the destination cannot be looked up when the panel returns (its folder was
	/// made unsearchable for that moment). The Save As or copy is refused and reported; it never
	/// goes on to write whatever file the path names once the folder can be searched again.
	@Test(arguments: [false, true])
	func aDestinationThatCannotBeCapturedIsRefused(copy: Bool) async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("opened\n", to: "source.txt", in: directory)
		let unrelated = try write("private\n", to: "unrelated.txt", in: directory)
		let locked = directory.appendingPathComponent("locked", isDirectory: true)
		try FileManager.default.createDirectory(at: locked, withIntermediateDirectories: false)
		defer { chmod(locked.path, 0o755) }
		let destination = locked.appendingPathComponent("destination.txt")

		var errors: [Error] = []
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true },
			reloadModified: { _ in false },
			keepDeletedFile: { _ in true },
			createMissingFile: { _ in false },
			reportError: { errors.append($0) })
		let app = AppModel(
			decisions: decisions,
			panels: AppPanels(
				open: { _ in [] },
				save: { _, _ in
					chmod(locked.path, 0)
					return destination
				}),
			modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		workspace.store.ioStep = { step in
			guard step == .resolving else { return }
			chmod(locked.path, 0o755)
			try FileManager.default.createSymbolicLink(at: destination, withDestinationURL: unrelated)
		}

		if copy {
			await app.saveCopyAsActive()
		} else {
			#expect(await app.saveAsActive() == false)
		}

		#expect(try Data(contentsOf: unrelated) == Data("private\n".utf8))
		#expect(errors.count == 1)
		#expect(buffer.isDirty)
		#expect(buffer.fileURL == document.standardizedFileURL)
		#expect(!workspace.isAsking)
	}

	/// Save As onto a symbolic link that is there when the panel returns writes the link's target and
	/// keeps the link, as Save does (ENC-SAVE-1): the destination is bound to the file the link names.
	@Test func saveAsOntoAnExistingSymlinkWritesItsTarget() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("opened\n", to: "source.txt", in: directory)
		let target = try write("old\n", to: "target.txt", in: directory)
		let link = directory.appendingPathComponent("link.txt")
		try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)

		var errors: [Error] = []
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard }, saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true }, reloadModified: { _ in false }, keepDeletedFile: { _ in true },
			createMissingFile: { _ in false }, reportError: { errors.append($0) })
		let app = AppModel(
			decisions: decisions, panels: AppPanels(open: { _ in [] }, save: { _, _ in link }),
			modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		_ = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		#expect(await app.saveAsActive())

		#expect(errors.isEmpty)
		#expect(try Data(contentsOf: target) == Data("edited\n".utf8))
		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
	}

	// MARK: - Encoding

	@Test func anEncodingQuestionOwnsTheWorkspaceUntilItIsAnswered() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write("one\n", to: "encode-gate-a.txt", in: directory)

		let box = ModelBox()
		let log = PanelLog()
		var observed: [String] = []
		let prompts = BufferPrompts(
			saveCurrentModification: { [weak box] in
				guard let box, let workspace = box.workspace, let app = box.app else { return false }
				observed.append("asking=\(workspace.isAsking)")
				observed.append("close=\(await workspace.closeActive())")
				observed.append("save=\(await app.saveActive())")
				await app.openFromPanel()
				observed.append("quit=\(app.beginQuit() == nil)")
				return false
			},
			loseUndoAbility: { true },
			reloadLosingChanges: { false },
			save: { _ in false })
		let app = AppModel(
			decisions: decliningDecisions(), prompts: prompts,
			panels: cancellingPanels(log) {
				observed.append("panel-shown")
			}, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		let buffer = try #require(await workspace.open(url: first))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(buffer.isDirty)
		let codePageBefore = buffer.encoding.codePage

		await app.encodeActive(inCodePage: 932)

		#expect(
			observed == ["asking=true", "close=cancelled", "save=false", "quit=true"])
		#expect(log.opens == 0)
		#expect(!workspace.isAsking)
		// The question was declined, so nothing was re-encoded and the text is untouched.
		#expect(buffer.encoding.codePage == codePageBefore)
		#expect(buffer.text == Data("edited\n".utf8))
		#expect(buffer.isDirty)
	}

	// MARK: - Quit

	@Test func theQuitOwnsTheWorkspaceBeforeTheFirstAnswer() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write("one\n", to: "quit-gate-a.txt", in: directory)
		let second = try write("two\n", to: "quit-gate-b.txt", in: directory)

		let app = AppModel(
			decisions: decliningDecisions(),
			prompts: BufferPrompts(
				saveCurrentModification: { true }, loseUndoAbility: { true },
				reloadLosingChanges: { false }, save: { _ in false }), modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: first))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(buffer.isDirty)

		// `applicationShouldTerminate` takes the gate synchronously: from the moment it returns, no
		// command may run, which this checks before the first question is even asked.
		let quit = try #require(app.beginQuit())
		#expect(workspace.isAsking)

		var observed: [String] = []
		observed.append("close=\(await workspace.closeActive())")
		observed.append("open=\(await workspace.open(url: second) == nil)")
		observed.append("save=\(await app.saveActive())")
		observed.append("new=\((try? await workspace.newDocument()) == nil)")
		observed.append("quit=\(app.beginQuit() == nil)")
		#expect(
			observed == ["close=cancelled", "open=true", "save=false", "new=true", "quit=true"])

		// No window means the sheet cannot be shown, so the question answers Cancel and the quit
		// stops; either way the gate is released and nothing was closed.
		#expect(await quit() == false)
		#expect(!workspace.isAsking)
		#expect(workspace.store.buffer(id: buffer.id) === buffer)
		#expect(buffer.text == Data("edited\n".utf8))
	}

	// MARK: - Panels

	@Test func theOpenAndSavePanelsOwnTheWorkspaceWhileTheyShow() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write("one\n", to: "panel-gate-a.txt", in: directory)
		let second = try write("two\n", to: "panel-gate-b.txt", in: directory)

		let box = ModelBox()
		let log = PanelLog()
		var observed: [String] = []
		let panels = cancellingPanels(log) { [weak box] in
			guard let box, let workspace = box.workspace, let app = box.app else { return }
			observed.append("open-asking=\(workspace.isAsking)")
			observed.append("open-close=\(await workspace.closeActive())")
			observed.append("open-save=\(await app.saveActive())")
			observed.append("open-quit=\(app.beginQuit() == nil)")
		}
		let app = AppModel(
			decisions: decliningDecisions(),
			prompts: BufferPrompts(
				saveCurrentModification: { true }, loseUndoAbility: { true },
				reloadLosingChanges: { false }, save: { _ in true }), panels: panels, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		let buffer = try #require(await workspace.open(url: first))
		_ = try #require(await workspace.open(url: second))
		await workspace.activate(buffer.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		await app.openFromPanel()
		#expect(await app.saveAsActive() == false)
		await app.saveCopyAsActive()

		#expect(
			observed == ["open-asking=true", "open-close=cancelled", "open-save=false", "open-quit=true"]
		)
		// Both save commands showed their panel inside the gate, then cancelled.
		#expect(log.opens == 1)
		#expect(log.saves == 2)
		#expect(!workspace.isAsking)
		// Cancelled panels change nothing.
		#expect(buffer.isDirty)
		#expect(buffer.fileURL == first.standardizedFileURL)
	}

	/// X7: the save panel is a sheet on the workspace window when there is one, like every other
	/// prompt. The panel is handed the window every other prompt uses (`promptWindow`) and may suspend
	/// while it shows; Save As, Save a Copy As and Save on an untitled buffer keep the workspace's gate
	/// for the whole time, and a cancel changes nothing.
	///
	/// No window is shown here: a visible window would become `promptWindow` for the app tests that run
	/// at the same time, and their prompts would wait on real sheets. So `promptWindow` is nil and the
	/// sheet branch of `AppPanels.system` is not run by this test.
	@Test func theSavePanelIsHandedTheWindowAndOwnsTheWorkspaceWhileItShows() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write("one\n", to: "save-sheet.txt", in: directory)

		let box = ModelBox()
		var observed: [String] = []
		var hosts: [NSWindow?] = []
		let panels = AppPanels(
			open: { _ in [] },
			save: { [weak box] _, host in
				hosts.append(host)
				// The panel is up and waiting for the user.
				await Task.yield()
				guard let box, let workspace = box.workspace, let app = box.app else { return nil }
				observed.append("asking=\(workspace.isAsking)")
				observed.append("close=\(await workspace.closeActive())")
				observed.append("save=\(await app.saveActive())")
				observed.append("quit=\(app.beginQuit() == nil)")
				return nil
			})
		let app = AppModel(
			// The app's own decisions, so File > Save on an untitled buffer reaches the panel through
			// `save(_:)` exactly as in the app.
			decisions: nil, prompts: nil, panels: panels,
			modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace
		let buffer = try #require(await workspace.open(url: url))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		let host = app.promptWindow

		#expect(await app.saveAsActive() == false)
		await app.saveCopyAsActive()
		let untitled = try await workspace.newDocument()
		try workspace.pane(.main).editor.setText(Data("new text\n".utf8))
		#expect(await app.saveActive() == false)

		#expect(hosts.count == 3)
		#expect(hosts.allSatisfy { $0 === host })
		let refused = ["asking=true", "close=cancelled", "save=false", "quit=true"]
		#expect(observed == refused + refused + refused)
		#expect(!workspace.isAsking)
		#expect(buffer.isDirty)
		#expect(buffer.fileURL == url.standardizedFileURL)
		#expect(untitled.isUntitled && untitled.isDirty)
	}

	// MARK: - External opens

	/// A file the Finder, the Dock or `open -a` delivers while a question is up must not be lost: it
	/// stays queued in arrival order and opens when the workspace is free again.
	@Test func externalOpensQueuedDuringAQuestionOpenAfterwardsInArrivalOrder() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try write("edited later\n", to: "queue-edited.txt", in: directory)
		let first = try write("first arrival\n", to: "queue-first.txt", in: directory)
		let second = try write("second arrival\n", to: "queue-second.txt", in: directory)

		let box = ModelBox()
		var observed: [String] = []
		let prompts = BufferPrompts(
			saveCurrentModification: { true },
			loseUndoAbility: { true },
			reloadLosingChanges: { [weak box] in
				guard let box, let app = box.app, let workspace = box.workspace else { return false }
				observed.append("asking=\(workspace.isAsking)")
				// The Finder hands over two files while the answer is pending, and the real drain runs.
				app.queueExternalOpen([first, second])
				await app.flushPendingOpens()
				let openedEarly =
					workspace.store.buffer(forURL: first) != nil
					|| workspace.store.buffer(forURL: second) != nil
				observed.append("opened=\(openedEarly)")
				observed.append("queued=\(app.pendingOpenURLs.count)")
				observed.append("asking2=\(workspace.isAsking)")
				return false
			},
			save: { _ in true })
		let app = AppModel(decisions: decliningDecisions(), prompts: prompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		let edited = try #require(await workspace.open(url: document))
		try workspace.pane(.main).editor.setText(Data("dirty\n".utf8))
		#expect(edited.isDirty)

		await app.reloadActiveFromDisk()

		#expect(
			observed == [
				"asking=true", "opened=false", "queued=2", "asking2=true",
			])
		#expect(workspace.store.buffer(forURL: first) == nil)
		#expect(workspace.store.buffer(forURL: second) == nil)

		// Releasing the question is what drains the queue: nothing in this test asks again, so the two
		// files must open by themselves (bounded, so a missing wake-up fails instead of hanging).
		for _ in 0..<200 {
			if workspace.store.buffer(forURL: first) != nil,
				workspace.store.buffer(forURL: second) != nil
			{
				break
			}
			await Task.yield()
		}
		let firstBuffer = try #require(workspace.store.buffer(forURL: first))
		let secondBuffer = try #require(workspace.store.buffer(forURL: second))
		#expect(firstBuffer.text == Data("first arrival\n".utf8))
		#expect(secondBuffer.text == Data("second arrival\n".utf8))
		// Arrival order decides the tab order: the first file is to the left of the second.
		let tabs = workspace.tabs(.main).buffers
		let firstIndex = try #require(tabs.firstIndex(of: firstBuffer.id))
		let secondIndex = try #require(tabs.firstIndex(of: secondBuffer.id))
		#expect(firstIndex < secondIndex)
		// Each request was handled once, and the queue is empty rather than dropped or repeated.
		#expect(app.pendingOpenURLs.isEmpty)
		#expect(workspace.store.buffers.filter { $0 === firstBuffer }.count == 1)
		#expect(workspace.store.buffers.filter { $0 === secondBuffer }.count == 1)
		#expect(!workspace.isAsking)
	}

	/// Two drains can be asked for at once — the window's task and the wake-up after a question. They
	/// must not both take the same queued path: that would drop a request neither one ran.
	@Test func twoDrainsAtOnceOpenEveryQueuedPathExactlyOnce() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write("one\n", to: "drain-a.txt", in: directory)
		let second = try write("two\n", to: "drain-b.txt", in: directory)

		let app = AppModel(decisions: decliningDecisions(), prompts: BufferPrompts(
			saveCurrentModification: { true }, loseUndoAbility: { true },
			reloadLosingChanges: { false }, save: { _ in true }), modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)

		app.queueExternalOpen([first, second])
		async let windowTask: Void = app.flushPendingOpens()
		async let wakeUp: Void = app.flushPendingOpens()
		_ = await (windowTask, wakeUp)

		#expect(app.pendingOpenURLs.isEmpty)
		let firstBuffer = try #require(workspace.store.buffer(forURL: first))
		let secondBuffer = try #require(workspace.store.buffer(forURL: second))
		#expect(firstBuffer.text == Data("one\n".utf8))
		#expect(secondBuffer.text == Data("two\n".utf8))
		#expect(workspace.store.buffers.filter { $0 === firstBuffer }.count == 1)
		#expect(workspace.store.buffers.filter { $0 === secondBuffer }.count == 1)
		let tabs = workspace.tabs(.main).buffers
		let firstIndex = try #require(tabs.firstIndex(of: firstBuffer.id))
		let secondIndex = try #require(tabs.firstIndex(of: secondBuffer.id))
		#expect(firstIndex < secondIndex)
	}

	/// A drain can be asked for again while it is still asking something — the wake-up after a question,
	/// or the window's task. It must then wait: asking twice shows the same question twice, and the
	/// second drain would drop the request the first one never ran.
	@Test func aDrainAskedForWhileItIsAskingDoesNotAskTwiceOrDropTheNextPath() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let missing = directory.appendingPathComponent("drain-missing.txt")
		let second = try write("second\n", to: "drain-after-missing.txt", in: directory)

		let box = ModelBox()
		var observed: [String] = []
		var createCalls: [URL] = []
		var reentered = false
		let decisions = WorkspaceDecisions(
			saveBeforeClose: { _ in .discard },
			saveBeforeCloseMany: { _, _ in .discard },
			save: { _ in true },
			reloadModified: { _ in false },
			keepDeletedFile: { _ in true },
			createMissingFile: { url in
				guard let app = box.app, let workspace = box.workspace else { return false }
				createCalls.append(url)
				observed.append("asked=\(workspace.isAsking)")
				// The wake-up that a gate close starts, while this drain is still asking.
				if !reentered {
					reentered = true
					await app.flushPendingOpens()
					observed.append("after-reentry=\(app.pendingOpenURLs.count)")
				}
				return false  // Decline: the missing file's request is done with.
			},
			reportError: { _ in })
		let app = AppModel(decisions: decisions, prompts: BufferPrompts(
			saveCurrentModification: { true }, loseUndoAbility: { true },
			reloadLosingChanges: { false }, save: { _ in true }), modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		app.queueExternalOpen([missing, second])
		await app.flushPendingOpens()

		// One question for the missing file, no second drain taking it, and the path behind it opened.
		#expect(observed == ["asked=true", "after-reentry=2"])
		#expect(createCalls == [missing])
		#expect(app.pendingOpenURLs.isEmpty)
		#expect(workspace.store.buffer(forURL: missing) == nil)
		let opened = try #require(workspace.store.buffer(forURL: second))
		#expect(opened.text == Data("second\n".utf8))
		#expect(workspace.store.buffers.filter { $0 === opened }.count == 1)
	}

	// MARK: - Save

	@Test func saveIsRefusedWhileAQuestionOwnsTheWorkspaceAndWorksWhenItDoesNot() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write("one\n", to: "save-gate.txt", in: directory)

		let box = ModelBox()
		var observed: [String] = []
		let prompts = BufferPrompts(
			saveCurrentModification: { true },
			loseUndoAbility: { true },
			reloadLosingChanges: { [weak box] in
				guard let box, let app = box.app, let workspace = box.workspace else { return false }
				observed.append("asking=\(workspace.isAsking)")
				observed.append("save=\(await app.saveActive())")
				observed.append("saveAll=\(await workspace.saveAll())")
				return false
			},
			save: { buffer in
				try buffer.save()
				return true
			})
		let app = AppModel(decisions: decliningDecisions(saving: true), prompts: prompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		box.app = app
		box.workspace = workspace

		let buffer = try #require(await workspace.open(url: url))
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		await app.reloadActiveFromDisk()
		#expect(observed == ["asking=true", "save=false", "saveAll=false"])

		// Once the answer is in, the same command saves the file.
		#expect(await app.saveActive())
		#expect(!buffer.isDirty)
		#expect(try Data(contentsOf: url) == Data("edited\n".utf8))
	}

	// MARK: - Where a question is shown, and New during one

	/// File > New and the tab bar's "+" are refused silently while a question owns the workspace, as
	/// Close is: no error alert is stacked over the question (VIEW-EXT-1).
	@Test func newIsRefusedSilentlyWhileAQuestionOwnsTheWorkspace() async throws {
		var reported: [String] = []
		var decisions = decliningDecisions()
		decisions.reportError = { reported.append(String(describing: $0)) }
		let app = AppModel(decisions: decisions, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let before = workspace.store.buffers.count

		await workspace.withPromptGate {
			await app.newDocument()
			await app.newDocument(in: .main)
		}
		#expect(reported.isEmpty)
		#expect(workspace.store.buffers.count == before)

		await app.newDocument(in: .main)
		#expect(workspace.store.buffers.count == before + 1)
	}

	/// A question is a sheet on the visible workspace window, whatever is key: an error alert shown
	/// as a sheet on it, or another window such as the About panel. Hosted on either, the question
	/// would be destroyed with it, its answer would never arrive and the gate would stay held:
	/// nothing could be closed, saved or quit (VIEW-EXT-1). Without a workspace window it is the
	/// top-level window under the key window's sheets.
	///
	/// The windows are ordered in, transparent, and closed again in the same main-actor turn (no
	/// await), so no other test can see one as its `promptWindow`.
	@Test func aQuestionIsHostedByTheWorkspaceWindowNotByWhateverIsKey() throws {
		func makeWindow(_ width: CGFloat) -> NSWindow {
			let window = NSWindow(
				contentRect: NSRect(x: 0, y: 0, width: width, height: 100), styleMask: [.titled],
				backing: .buffered, defer: false)
			window.isReleasedWhenClosed = false
			window.alphaValue = 0
			return window
		}
		let workspace = makeWindow(400)
		workspace.identifier = SheetHost.workspaceWindowID
		let about = makeWindow(300)
		let alert = makeWindow(200)
		let other = makeWindow(350)
		let otherAlert = makeWindow(150)
		workspace.orderBack(nil)
		about.orderBack(nil)
		workspace.beginSheet(alert)
		other.beginSheet(otherAlert)
		defer {
			workspace.endSheet(alert)
			other.endSheet(otherAlert)
			for window in [workspace, about, alert, other, otherAlert] {
				window.close()
			}
		}
		try #require(workspace.isVisible && alert.sheetParent === workspace)

		let windows = [about, alert, workspace]
		#expect(SheetHost.choose(windows: windows, key: about, main: about) === workspace)
		#expect(SheetHost.choose(windows: windows, key: alert, main: workspace) === workspace)
		#expect(SheetHost.choose(windows: [otherAlert, other], key: otherAlert, main: nil) === other)
		#expect(SheetHost.choose(windows: [], key: nil, main: nil) == nil)
	}

	/// A prompt waits until the window shows no sheet before it begins its own: an Open or Save panel
	/// begun over an alert never appears and never answers (VIEW-EXT-1).
	@Test func aPromptWaitsUntilTheWindowShowsNoOtherSheet() async {
		var checks = 0
		await SheetHost.waitUntilFree {
			checks += 1
			return checks < 4
		}
		#expect(checks == 4)
	}

	/// A cancelled task still waits between checks: the window drain's task is cancelled at quit,
	/// possibly while a question is waiting, and must not turn the wait into a busy loop.
	@Test func aCancelledPromptStillWaitsBetweenChecks() async {
		let task = Task { @MainActor in
			var checks = 0
			let start = ContinuousClock.now
			await SheetHost.waitUntilFree {
				checks += 1
				return checks < 4
			}
			return ContinuousClock.now - start
		}
		task.cancel()
		#expect(await task.value >= .milliseconds(120))
	}
}
