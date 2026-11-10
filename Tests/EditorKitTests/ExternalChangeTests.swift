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
}
