import AppKit
import Foundation
import Testing

@testable import EditorKit

/// The lifecycle rules the review found unproven: quitting with dirty buffers (fix 5) and the
/// routing every opened file goes through (fix 11, VIEW-OPEN-1).
@MainActor
struct LifecycleTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Quitting (fix 5)

	private func dirtyBuffer(_ number: Int) throws -> Buffer {
		let buffer = try Buffer.untitled(number: number)
		try buffer.editor.setText(Data("edited\n".utf8))
		return buffer
	}

	@Test func terminationSavesEachDirtyBufferWhenAsked() async throws {
		let first = try dirtyBuffer(1)
		let second = try dirtyBuffer(2)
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
		let first = try dirtyBuffer(1)
		let second = try dirtyBuffer(2)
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
		let first = try dirtyBuffer(1)
		let second = try dirtyBuffer(2)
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
		let first = try dirtyBuffer(1)
		let second = try dirtyBuffer(2)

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

	// MARK: - Opening files (VIEW-OPEN-1, fix 11)

	private static let existingFolder = URL(fileURLWithPath: "/tmp")
	private static let openFile = URL(fileURLWithPath: "/tmp/already-open.txt")
	private static let otherFile = URL(fileURLWithPath: "/tmp/other.txt")
	private static let missingFile = URL(fileURLWithPath: "/tmp/missing.txt")
	private static let missingFolderFile = URL(fileURLWithPath: "/tmp/no-such-folder/missing.txt")

	private func environment(
		openFiles: [URL] = [],
		frontCanBeReplaced: Bool = false,
		existing: Set<String> = [existingFolder.path, openFile.path, otherFile.path],
		folders: Set<String> = [existingFolder.path],
		caseInsensitive: Bool = false
	) -> DocumentOpener.Environment {
		DocumentOpener.Environment(
			openFileURLs: openFiles,
			frontBufferCanBeReplaced: frontCanBeReplaced,
			fileExists: { existing.contains($0.path) },
			directoryExists: { folders.contains($0.path) },
			comparesCaseInsensitively: caseInsensitive)
	}

	@Test func openingAnAlreadyOpenFileFocusesItsWindow() {
		let plan = DocumentOpener.plan(
			for: Self.openFile,
			in: environment(openFiles: [Self.openFile], frontCanBeReplaced: true))

		#expect(plan == .focus(Self.openFile))
	}

	@Test func openingReplacesACleanUntitledFrontWindow() {
		let plan = DocumentOpener.plan(
			for: Self.otherFile, in: environment(frontCanBeReplaced: true))

		#expect(plan == .replaceFront(Self.otherFile))
	}

	@Test func openingAnyOtherFileGetsANewWindow() {
		let plan = DocumentOpener.plan(for: Self.otherFile, in: environment())

		#expect(plan == .newWindow(Self.otherFile))
	}

	@Test func openingAMissingFileInAnExistingFolderAsksToCreateIt() {
		let plan = DocumentOpener.plan(for: Self.missingFile, in: environment())

		#expect(plan == .askToCreate(Self.missingFile))
	}

	@Test func openingAFileInAMissingFolderFails() {
		let plan = DocumentOpener.plan(for: Self.missingFolderFile, in: environment())

		#expect(
			plan
				== .failure(
					.folderMissing(
						path: Self.missingFolderFile.path,
						folder: "/tmp/no-such-folder")))
	}

	@Test func caseInsensitiveVolumesTreatDifferentCasingAsTheSameFile() {
		let upper = URL(fileURLWithPath: "/tmp/Already-Open.txt")
		let insensitive = DocumentOpener.plan(
			for: upper,
			in: environment(openFiles: [Self.openFile], caseInsensitive: true))
		#expect(insensitive == .focus(Self.openFile))

		// On a case-sensitive volume the differently-cased path is a different file, and it does not
		// exist: the open asks to create it.
		let sensitive = DocumentOpener.plan(
			for: upper,
			in: environment(openFiles: [Self.openFile], caseInsensitive: false))
		#expect(sensitive == .askToCreate(upper))
	}

	@Test func commandLineArgumentsAreTreatedAsFiles() {
		// Options are skipped, including the value a -NS… / -Apple… option carries; relative paths
		// resolve against the current directory (VIEW-OPEN-1: command-line files use the same path).
		let urls = CommandLineFiles.paths(
			in: ["-NSDocumentRevisionsDebugMode", "YES", "notes.txt", "-psn_0_1", "/tmp/absolute.txt"],
			currentDirectory: "/Users/example")

		#expect(
			urls == [
				URL(fileURLWithPath: "/Users/example/notes.txt"),
				URL(fileURLWithPath: "/tmp/absolute.txt"),
			])
	}
}
