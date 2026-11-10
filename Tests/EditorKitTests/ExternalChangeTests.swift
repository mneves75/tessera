import AppKit
import Foundation
import Testing

@testable import EditorKit

/// External change detection: `Buffer::checkFileState` and the reaction to it (VIEW-EXT-1).
@MainActor
struct ExternalChangeTests {
	init() {
		_ = NSApplication.shared
	}

	/// One workspace whose file probe answers for the files a test writes.
	@MainActor
	private final class Fixture {
		let directory: URL
		let workspace: Workspace
		let decisions: TestDecisions
		var identities: [String: FileIdentity]

		init(
			directory: URL, workspace: Workspace, decisions: TestDecisions,
			identities: [String: FileIdentity]
		) {
			self.directory = directory
			self.workspace = workspace
			self.decisions = decisions
			self.identities = identities
		}

		func modify(_ url: URL, to text: String, secondsLater: TimeInterval = 10) throws {
			try TestSupport.write(text, to: url.lastPathComponent, in: directory)
			identities[Self.key(url)] = FileIdentity(
				exists: true,
				modificationDate: Date().addingTimeInterval(secondsLater),
				isReadOnly: false)
			workspace.store.fileProbe = probe()
		}

		func delete(_ url: URL) {
			identities[Self.key(url)] = FileIdentity(
				exists: false, modificationDate: nil, isReadOnly: false)
			workspace.store.fileProbe = probe()
		}

		func restore(_ url: URL, secondsLater: TimeInterval = 20) {
			identities[Self.key(url)] = FileIdentity(
				exists: true, modificationDate: Date().addingTimeInterval(secondsLater),
				isReadOnly: false)
			workspace.store.fileProbe = probe()
		}

		func backdate(_ url: URL, by seconds: TimeInterval = 10) {
			let current = identities[Self.key(url)]?.modificationDate ?? Date()
			identities[Self.key(url)] = FileIdentity(
				exists: true, modificationDate: current.addingTimeInterval(-seconds),
				isReadOnly: false)
			workspace.store.fileProbe = probe()
		}

		func probe() -> FileProbe {
			let identities = self.identities
			return FileProbe(
				identity: { url in identities[Self.key(url)] ?? .system(of: url) },
				isDirectory: { _ in true })
		}

		private static func key(_ url: URL) -> String {
			url.standardizedFileURL.path
		}
	}

	/// A workspace and one buffer opened from `name`, with the probe already answering for it.
	private func fixture(
		_ name: String, text: String, decisions: TestDecisions = TestDecisions()
	) async throws -> (Fixture, Buffer, URL) {
		let directory = try TestSupport.temporaryDirectory()
		let url = try TestSupport.write(text, to: name, in: directory)
		let fixture = Fixture(
			directory: directory,
			workspace: try TestSupport.workspace(decisions),
			decisions: decisions,
			identities: [:])
		fixture.identities[url.standardizedFileURL.path] = .system(of: url)
		fixture.workspace.store.fileProbe = fixture.probe()
		let buffer = try #require(await fixture.workspace.open(url: url))
		return (fixture, buffer, url)
	}

	// MARK: - Auto-detection values

	@Test func everyAutoDetectionValueMapsToNotepadPlusFlags() {
		// Parameters.cpp:6169-6196 binds these nine strings to the three cd* flag bits.
		#expect(AutoDetection.allCases.count == 9)
		#expect(AutoDetection.default == .yes)
		#expect(!AutoDetection.no.isEnabled)

		let scopes = AutoDetection.allCases.filter(\.checksAllBuffers)
		#expect(
			Set(scopes) == [.yesOld, .autoOld, .updateToEndOld, .autoUpdateToEndOld])

		let silent = AutoDetection.allCases.filter(\.silentlyReloads)
		#expect(Set(silent) == [.auto, .autoUpdateToEnd, .autoOld, .autoUpdateToEndOld])

		let toEnd = AutoDetection.allCases.filter(\.scrollsToEnd)
		#expect(Set(toEnd) == [.updateToEnd, .autoUpdateToEnd, .updateToEndOld, .autoUpdateToEndOld])
	}

	@Test func noDisablesTheCheck() async throws {
		let (fixture, _, url) = try await fixture("quiet.txt", text: "one\n")
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.workspace.autoDetection = .no
		fixture.decisions.reloadAnswer = true

		try fixture.modify(url, to: "two\n")
		await fixture.workspace.checkExternalChanges()

		#expect(fixture.decisions.reloadCalls.isEmpty)
	}

	// MARK: - A modified file

	@Test func aModifiedCleanFileUnderYesAsksAndReloads() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = true
		let (fixture, buffer, url) = try await fixture("yes.txt", text: "one\n", decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		#expect(fixture.workspace.autoDetection == .yes)

		try fixture.modify(url, to: "two\n")
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.text == Data("two\n".utf8))
		#expect(!buffer.isDirty)
		#expect(buffer.fileStatus == .regular)
	}

	@Test func aModifiedCleanFileUnderAutoReloadsWithoutAsking() async throws {
		let decisions = TestDecisions()
		// A prompt would answer No; the silent reload must not ask at all.
		decisions.reloadAnswer = false
		let (fixture, buffer, url) = try await fixture("auto.txt", text: "one\n", decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.workspace.autoDetection = .auto

		try fixture.modify(url, to: "two\n")
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.isEmpty)
		#expect(buffer.text == Data("two\n".utf8))
		#expect(!buffer.isDirty)
	}

	@Test func aModifiedDirtyFileUnderAutoAsksAndNoKeepsTheEdits() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = false
		let (fixture, buffer, url) = try await fixture("dirty-auto.txt", text: "one\n", decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.workspace.autoDetection = .auto
		try fixture.workspace.pane(.main).editor.setText(Data("mine\n".utf8))
		#expect(buffer.isDirty)

		try fixture.modify(url, to: "theirs\n")
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.text == Data("mine\n".utf8))
		#expect(buffer.isDirty)
	}

	@Test func anOlderTimestampAlsoCounts() async throws {
		let (fixture, buffer, url) = try await fixture("older.txt", text: "one\n")
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.decisions.reloadAnswer = false

		// Buffer.cpp:536-540: a last-write time earlier than the buffer's is a change too.
		fixture.backdate(url)
		await fixture.workspace.checkExternalChanges()

		#expect(fixture.decisions.reloadCalls.count == 1)
		#expect(buffer.isDirty)
	}

	// MARK: - A deleted file

	@Test func aDeletedFileIsKeptAsADirtyBufferWhenAsked() async throws {
		let (fixture, buffer, url) = try await fixture("deleted.txt", text: "one\n")
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.decisions.keepAnswer = true
		await fixture.workspace.cloneActiveToOtherView()

		fixture.delete(url)
		await fixture.workspace.checkExternalChanges()

		#expect(fixture.decisions.keepCalls.count == 1)
		#expect(buffer.fileStatus == .deleted)
		#expect(buffer.isDirty)
		#expect(fixture.workspace.tabs(.main).contains(buffer.id))
		#expect(fixture.workspace.tabs(.sub).contains(buffer.id))
		#expect(fixture.decisions.saveBeforeCloseCalls.isEmpty)
	}

	@Test func aDeletedFileIsClosedInBothViewsWithoutASavePromptWhenNotKept() async throws {
		let (fixture, buffer, url) = try await fixture("gone.txt", text: "one\n")
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.decisions.keepAnswer = false
		await fixture.workspace.cloneActiveToOtherView()
		// Make it dirty, so a save prompt would be due if the close path asked.
		try fixture.workspace.pane(.sub).editor.setText(Data("edited\n".utf8))

		fixture.delete(url)
		await fixture.workspace.checkExternalChanges()

		#expect(fixture.decisions.keepCalls.count == 1)
		#expect(fixture.decisions.saveBeforeCloseCalls.isEmpty)
		#expect(!fixture.workspace.tabs(.main).contains(buffer.id))
		#expect(!fixture.workspace.tabs(.sub).contains(buffer.id))
		#expect(fixture.workspace.store.buffer(id: buffer.id) == nil)
	}

	@Test func aRestoredFileCountsAsModifiedAgain() async throws {
		let decisions = TestDecisions()
		let (fixture, buffer, url) = try await fixture("restored.txt", text: "one\n", decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		decisions.keepAnswer = true
		fixture.delete(url)
		await fixture.workspace.checkExternalChanges()
		#expect(buffer.fileStatus == .deleted)

		decisions.reloadAnswer = true
		fixture.restore(url)
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.fileStatus == .regular)
		#expect(!buffer.isDirty)
	}

	// MARK: - Scope

	@Test func yesChecksOnlyTheCurrentBuffersAndYesOldChecksThemAll() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = false
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let aURL = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let bURL = try TestSupport.write("b\n", to: "b.txt", in: directory)
		let cURL = try TestSupport.write("c\n", to: "c.txt", in: directory)

		var identities: [String: FileIdentity] = [
			aURL.path: .system(of: aURL),
			bURL.path: .system(of: bURL),
			cURL.path: .system(of: cURL),
		]
		let workspace = try TestSupport.workspace(decisions)
		workspace.store.fileProbe = FileProbe(
			identity: { identities[$0.standardizedFileURL.path] ?? .system(of: $0) },
			isDirectory: { _ in true })

		let a = try #require(await workspace.open(url: aURL))
		let b = try #require(await workspace.open(url: bURL))
		// The sub view is visible and shows a third buffer, so "current" covers two buffers.
		let c = try #require(await workspace.open(url: cURL))
		await workspace.cloneActiveToOtherView()
		await workspace.activate(a.id, in: .main)
		#expect(workspace.isSubViewVisible)
		#expect(workspace.tabs(.main).activeID == a.id)
		#expect(workspace.tabs(.sub).activeID == c.id)

		// b.txt changes on disk but is not the current buffer of either visible view.
		identities[bURL.path] = FileIdentity(
			exists: true, modificationDate: Date().addingTimeInterval(60), isReadOnly: false)

		await workspace.checkExternalChanges()
		#expect(decisions.reloadCalls.isEmpty)

		// The …Old values check every open file (FileManager::checkFilesystemChanges).
		workspace.autoDetection = .yesOld
		await workspace.checkExternalChanges()
		#expect(decisions.reloadCalls.map(\.id) == [b.id])
	}

	// MARK: - Scope: the other view and tab activation

	@Test func theOtherViewsCurrentBufferIsCheckedToo() async throws {
		let decisions = TestDecisions()
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let aURL = try TestSupport.write("a\n", to: "other-a.txt", in: directory)
		let bURL = try TestSupport.write("b\n", to: "other-b.txt", in: directory)

		var identities: [String: FileIdentity] = [
			aURL.path: .system(of: aURL), bURL.path: .system(of: bURL),
		]
		let workspace = try TestSupport.workspace(decisions)
		workspace.store.fileProbe = FileProbe(
			identity: { identities[$0.standardizedFileURL.path] ?? .system(of: $0) },
			isDirectory: { _ in true })

		_ = try #require(await workspace.open(url: aURL))
		let b = try #require(await workspace.open(url: bURL))
		await workspace.cloneActiveToOtherView()
		await workspace.activate(try #require(workspace.tabs(.main).buffers.first), in: .main)
		#expect(workspace.isSubViewVisible)
		#expect(workspace.tabs(.sub).activeID == b.id)

		identities[bURL.path] = FileIdentity(
			exists: true, modificationDate: Date().addingTimeInterval(60), isReadOnly: false)

		await workspace.checkExternalChanges()

		// `FileManager::checkFilesystemChanges` checks the current file of every visible view
		// (Buffer.cpp:850-882), so the other view's buffer is in scope.
		#expect(decisions.reloadCalls.map(\.id) == [b.id])
	}

	@Test func activatingATabChecksItsFileOnDisk() async throws {
		let decisions = TestDecisions()
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let aURL = try TestSupport.write("a\n", to: "tab-a.txt", in: directory)
		let bURL = try TestSupport.write("b\n", to: "tab-b.txt", in: directory)

		var identities: [String: FileIdentity] = [
			aURL.path: .system(of: aURL), bURL.path: .system(of: bURL),
		]
		let workspace = try TestSupport.workspace(decisions)
		workspace.store.fileProbe = FileProbe(
			identity: { identities[$0.standardizedFileURL.path] ?? .system(of: $0) },
			isDirectory: { _ in true })

		_ = try #require(await workspace.open(url: aURL))
		let b = try #require(await workspace.open(url: bURL))
		await workspace.activate(try #require(workspace.tabs(.main).buffers.first), in: .main)

		// The background tab's file changed while another tab was active.
		identities[bURL.path] = FileIdentity(
			exists: true, modificationDate: Date().addingTimeInterval(60), isReadOnly: false)

		await workspace.activate(b.id, in: .main)

		// Activating a tab checks its file (Notepad_plus.cpp:7080-7088).
		#expect(decisions.reloadCalls.map(\.id) == [b.id])
	}

	// MARK: - A read-only attribute change is not a reload question

	@Test func aReadOnlyAttributeChangeDoesNotAskForAReloadAgain() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = false
		let (fixture, buffer, url) = try await fixture("attr.txt", text: "one\n", decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }

		try fixture.modify(url, to: "theirs\n")
		await fixture.workspace.checkExternalChanges()
		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.fileStatus == .modified)
		#expect(buffer.isDirty)

		// Only the file's read-only attribute changes: the status did not, so the refused reload is
		// not asked again (notifyBufferChanged reacts to BufferChangeStatus only,
		// Notepad_plus.cpp:6822).
		fixture.identities[url.standardizedFileURL.path] = FileIdentity(
			exists: true, modificationDate: buffer.diskModificationDate, isReadOnly: true)
		fixture.workspace.store.fileProbe = fixture.probe()

		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.isFileReadOnly)
		#expect(buffer.isReadOnly)
	}

	// MARK: - A reload keeps the position (NppIO.cpp:606-637)

	@Test func aReloadKeepsTheCaretAndTheFirstVisibleLine() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = true
		let text = (1...300).map { "line \($0)\n" }.joined()
		let (fixture, buffer, url) = try await fixture("position.txt", text: text, decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }

		let editor = fixture.workspace.pane(.main).editor
		editor.send(Sci.SCI_SETANCHOR, wParam: 500)
		editor.send(Sci.SCI_SETCURRENTPOS, wParam: 500)
		editor.send(Sci.SCI_SETFIRSTVISIBLELINE, wParam: 120)
		let visible = editor.send(Sci.SCI_GETFIRSTVISIBLELINE)

		try fixture.modify(url, to: text)
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.count == 1)
		#expect(buffer.text == Data(text.utf8))
		// The showing view saved its position before the load and re-applied it after.
		#expect(fixture.workspace.pane(.main).editor.send(Sci.SCI_GETCURRENTPOS) == 500)
		#expect(fixture.workspace.pane(.main).editor.send(Sci.SCI_GETFIRSTVISIBLELINE) == visible)
	}

	@Test func updateToEndScrollsToTheEndAfterAReload() async throws {
		let decisions = TestDecisions()
		let text = (1...300).map { "line \($0)\n" }.joined()
		let (fixture, buffer, url) = try await fixture("toend.txt", text: text, decisions: decisions)
		defer { try? FileManager.default.removeItem(at: fixture.directory) }
		fixture.workspace.autoDetection = .autoUpdateToEnd
		let editor = fixture.workspace.pane(.main).editor
		editor.send(Sci.SCI_SETANCHOR, wParam: 0)
		editor.send(Sci.SCI_SETCURRENTPOS, wParam: 0)

		// A clean buffer under `autoUpdate2End` is reloaded silently and then scrolled to the end
		// (`performPostReload`, Notepad_plus.cpp:6882-6890).
		try fixture.modify(url, to: text)
		await fixture.workspace.checkExternalChanges()

		#expect(decisions.reloadCalls.isEmpty)
		#expect(buffer.text == Data(text.utf8))
		#expect(editor.send(Sci.SCI_GETCURRENTPOS) == editor.send(Sci.SCI_GETLENGTH))
	}

	// MARK: - A save updates the timestamp

	@Test func aSaveUpdatesTheTimestampSoTheNextCheckSeesNoChange() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "timestamp.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try workspace.store.openBuffer(url: url)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		try buffer.save()

		// `save` records the file's new last-write time (Buffer.cpp:1730-1731, `checkFileState`).
		#expect(buffer.diskModificationDate == FileIdentity.system(of: url).modificationDate)
		#expect(!buffer.checkFileState())
		#expect(buffer.fileStatus == .regular)
	}

	@Test func aSymlinkReportsItsTargetsEditAndItsTargetsDeletion() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let target = try TestSupport.write("one\n", to: "symlink-target.txt", in: directory)
		let link = directory.appendingPathComponent("symlink-opened.txt")
		// The file a buffer holds may be a link: Tessera keeps the path that was opened and saves
		// through it, so the link stays a link (ENC-SAVE-1).
		try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)

		// What the buffer watches is the file it reads and writes, which is the link's target. With
		// the link's own attributes, an edit to the target would look unchanged (Buffer.cpp:521-541
		// reads the attributes of the file that was opened).
		let before = FileIdentity.system(of: link)
		#expect(before.exists)
		#expect(before.modificationDate == FileIdentity.system(of: target).modificationDate)

		try Data("two\n".utf8).write(to: target)
		let afterEdit = FileIdentity.system(of: link)
		#expect(afterEdit.exists)
		#expect(afterEdit.modificationDate != before.modificationDate)

		// The target gone leaves the link in place, and the buffer's file is gone with it
		// (Buffer.cpp:495-511).
		try FileManager.default.removeItem(at: target)
		#expect(!FileIdentity.system(of: link).exists)
	}

	@Test func aFileChangedWithinOneRunLoopPassIsSeen() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "identity.txt", in: directory)

		let before = FileIdentity.system(of: url)
		#expect(before.exists)
		#expect(!before.isReadOnly)

		// The second read happens in the same run-loop pass. URL.resourceValues answers from a cache
		// that can still hold the first read's values, so the identity comes from stat, which follows
		// a link to the file that is read and written (Buffer.cpp:521-541 reads the file attributes
		// fresh on every check).
		try Data("two\n".utf8).write(to: url)
		let after = FileIdentity.system(of: url)
		#expect(after.exists)
		#expect(after.modificationDate != before.modificationDate)
	}

	// MARK: - A buffer closed while its question is open

	@Test func aReloadAnswerForABufferClosedUnderTheQuestionIsIgnored() async throws {
		let decisions = TestDecisions()
		decisions.reloadAnswer = true
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let aURL = try TestSupport.write("a\n", to: "under-a.txt", in: directory)
		let bURL = try TestSupport.write("b\n", to: "under-b.txt", in: directory)

		var identities: [String: FileIdentity] = [
			aURL.path: .system(of: aURL), bURL.path: .system(of: bURL),
		]
		let workspace = try TestSupport.workspace(decisions)
		workspace.store.fileProbe = FileProbe(
			identity: { identities[$0.standardizedFileURL.path] ?? .system(of: $0) },
			isDirectory: { _ in true })

		let a = try #require(await workspace.open(url: aURL))
		let b = try #require(await workspace.open(url: bURL))
		await workspace.activate(a.id, in: .main)

		// The close that was already in flight releases the buffer while the reload question is open.
		decisions.whileAsking = { [weak workspace] in
			workspace?.closeWithoutAsking(a.id, in: .main)
		}
		identities[aURL.path] = FileIdentity(
			exists: true, modificationDate: Date().addingTimeInterval(60), isReadOnly: false)

		await workspace.checkExternalChanges()

		// No crash and no reload: the answer arrives for a buffer the store no longer holds, so the
		// reload must not touch the document the scratch view still holds for the other buffer.
		#expect(decisions.reloadCalls.count == 1)
		#expect(workspace.store.buffer(id: a.id) == nil)
		#expect(!workspace.tabs(.main).contains(a.id))
		#expect(b.text == Data("b\n".utf8))
		#expect(!b.isDirty)
	}
}
