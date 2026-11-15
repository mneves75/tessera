import AppKit
import Foundation
import Testing

@testable import EditorKit

/// The quit decision the app asks for when the workspace window closes (VIEW-QUIT-1 without
/// snapshots, which are M2b).
@MainActor
struct LifecycleTests {
	init() {
		_ = NSApplication.shared
	}

	private func makeStore() throws -> BufferStore {
		try #require(BufferStore(modelsDirectory: TestSupport.modelsDirectory))
	}

	private func dirtyBuffer(_ store: BufferStore) throws -> Buffer {
		let buffer = try store.newUntitledBuffer()
		try buffer.editor.setText(Data("edited\n".utf8))
		return buffer
	}

	// MARK: - Quitting

	@Test func terminationSavesEachDirtyBufferWhenAsked() async throws {
		let store = try makeStore()
		let first = try dirtyBuffer(store)
		let second = try dirtyBuffer(store)
		var saved: [Int] = []

		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first, second],
			ask: { _ in .save },
			save: { buffer in
				saved.append(buffer === first ? 1 : 2)
				return true
			})

		#expect(shouldQuit)
		#expect(saved == [1, 2])
	}

	@Test func terminationDiscardsWhenAsked() async throws {
		let store = try makeStore()
		let first = try dirtyBuffer(store)
		let second = try dirtyBuffer(store)
		var saves = 0

		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first, second],
			ask: { _ in .discard },
			save: { _ in
				saves += 1
				return true
			})

		#expect(shouldQuit)
		#expect(saves == 0)
	}

	@Test func terminationStopsOnTheBufferThatSaysCancel() async throws {
		let store = try makeStore()
		let first = try dirtyBuffer(store)
		let second = try dirtyBuffer(store)
		var asked = 0
		var saves = 0

		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first, second],
			ask: { buffer in
				asked += 1
				return buffer === first ? .save : .cancel
			},
			save: { _ in
				saves += 1
				return true
			})

		#expect(!shouldQuit)
		#expect(asked == 2)  // the second buffer was asked, and cancelled
		#expect(saves == 1)  // the first was saved
	}

	@Test func terminationStopsWhenASaveIsCancelledOrFails() async throws {
		let store = try makeStore()
		let first = try dirtyBuffer(store)
		let second = try dirtyBuffer(store)

		let cancelled = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first, second], ask: { _ in .save }, save: { _ in false })
		#expect(!cancelled)

		struct SaveFailed: Error {}
		let failed = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first], ask: { _ in .save }, save: { _ in throw SaveFailed() })
		#expect(!failed)
	}

	@Test func terminationIsImmediateWithNoDirtyBuffers() async {
		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [], ask: { _ in .cancel }, save: { _ in false })
		#expect(shouldQuit)
	}

	// MARK: - Command-line files (VIEW-OPEN-1's last input)

	@Test func commandLineArgumentsAreTreatedAsFiles() {
		// Options are skipped, including the value a -NS… / -Apple… option carries; relative paths
		// resolve against the current directory.
		let urls = CommandLineFiles.paths(
			in: ["-NSDocumentRevisionsDebugMode", "YES", "notes.txt", "-psn_0_1", "/tmp/absolute.txt"],
			currentDirectory: "/Users/example")

		#expect(
			urls == [
				URL(fileURLWithPath: "/Users/example/notes.txt"),
				URL(fileURLWithPath: "/tmp/absolute.txt"),
			])
	}

	@Test func terminationDoesNotAskAboutADirtyButEmptyUntitledBuffer() async throws {
		let store = try makeStore()
		let empty = try store.newUntitledBuffer()
		// Dirty and empty: every character was typed and then deleted, so nothing is left to lose.
		try empty.editor.setText(Data("typed\n".utf8))
		empty.editor.send(Sci.SCI_CLEARALL)
		#expect(empty.isDirty)
		#expect(empty.isEmpty)

		// The close-all pass skips `isUntitled() && docLength() == 0` (NppIO.cpp:1223-1226).
		#expect(!TerminationPlan.needsPrompt(empty))
		var asked = 0
		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [empty],
			ask: { _ in
				asked += 1
				return .cancel
			},
			save: { _ in false })
		#expect(shouldQuit)
		#expect(asked == 0)
	}

	@Test func terminationShowsASaveFailureAndCancelsTheQuit() async throws {
		let store = try makeStore()
		let first = try dirtyBuffer(store)
		struct SaveFailed: Error {}
		var reported: [Error] = []

		let shouldQuit = await TerminationPlan.shouldTerminate(
			dirtyBuffers: [first],
			ask: { _ in .save },
			save: { _ in throw SaveFailed() },
			reportError: { reported.append($0) })

		// The quit is cancelled and the failure is shown, not swallowed (VIEW-QUIT-1 step 3).
		#expect(!shouldQuit)
		#expect(reported.count == 1)
		#expect(reported.first is SaveFailed)
	}
}
