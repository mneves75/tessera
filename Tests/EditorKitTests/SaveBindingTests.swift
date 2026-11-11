import AppKit
import Foundation
import Testing

@testable import EditorKit

/// Save stays bound to the file that was opened (VIEW-EXT-1's safety addition, hardening K1;
/// MAC-SAVE-2's identity clause).
///
/// Every case uses real files in a temporary folder: the identity is the resolved target's device
/// and inode as `stat` reports them, and that cannot be faked without the file system.
@MainActor
struct SaveBindingTests {
	init() {
		_ = NSApplication.shared
	}

	private static func edit(_ buffer: Buffer, to text: String) throws {
		try buffer.editor.setText(Data(text.utf8))
		#expect(buffer.isDirty)
	}

	private static func read(_ url: URL) throws -> String {
		String(decoding: try Data(contentsOf: url), as: UTF8.self)
	}

	// MARK: - The candidate: a symbolic link swapped in after the file was opened

	@Test func aSymlinkSwappedInAfterOpeningIsNotWrittenThrough() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let shared = directory.appendingPathComponent("shared", isDirectory: true)
		let other = directory.appendingPathComponent("private", isDirectory: true)
		try FileManager.default.createDirectory(at: shared, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: shared)
		let unrelated = try TestSupport.write("private\n", to: "secret.txt", in: other)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "opened + edit\n")

		// Another principal replaces the directory entry with a link to a file this user can write.
		try FileManager.default.removeItem(at: document)
		try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(unrelated) == "private\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
		#expect(buffer.text == Data("opened + edit\n".utf8))
	}

	@Test func aSymlinkSwappedToAMissingTargetCreatesNothing() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let planted = directory.appendingPathComponent("planted.txt")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "edit\n")

		try FileManager.default.removeItem(at: document)
		try FileManager.default.createSymbolicLink(at: document, withDestinationURL: planted)

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(!FileManager.default.fileExists(atPath: planted.path))
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .deleted)
	}

	/// A deletion found by the check, answered Keep, then a link planted where the file was: the
	/// buffer recorded that no file is there, so a file appearing at the path is a change, not a
	/// place to write.
	@Test func aSymlinkPlantedAfterAKeptDeletionIsNotWrittenThrough() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let unrelated = try TestSupport.write("private\n", to: "secret.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		#expect(buffer.fileStatus == .deleted)
		try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(unrelated) == "private\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
	}

	/// A kept deletion, then a *dangling* link planted where the file was. `stat` follows the link and
	/// finds nothing, so the path still reads absent; the entry itself is the change, and the link's
	/// target is never created.
	@Test func aDanglingSymlinkPlantedAfterAKeptDeletionCreatesNothing() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let planted = directory.appendingPathComponent("planted.txt")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		#expect(buffer.fileStatus == .deleted)
		try FileManager.default.createSymbolicLink(at: document, withDestinationURL: planted)

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(!FileManager.default.fileExists(atPath: planted.path))
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
	}

	// MARK: - A change between Save's check and the write

	/// A probe that runs `change` at the start of its second question: Save's first check is
	/// answered before the change, and the check the write runs sees it. It stands in for another
	/// program that acts while the temporary file is written.
	private static func probeChangingBeforeTheSecondCheck(
		_ change: @escaping () throws -> Void
	) -> FileProbe {
		var calls = 0
		return FileProbe(
			identity: { url in
				calls += 1
				if calls == 2 {
					try? change()
				}
				return FileIdentity.system(of: url)
			},
			isDirectory: FileProbe.system.isDirectory)
	}

	@Test func aReplacementBetweenTheCheckAndTheWriteIsNotWrittenOver() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.fileProbe = Self.probeChangingBeforeTheSecondCheck {
			let fresh = try TestSupport.write("theirs\n", to: "doc.txt.new", in: directory)
			guard rename(fresh.path, document.path) == 0 else { throw CocoaError(.fileWriteUnknown) }
		}

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])
	}

	@Test func aFileCreatedBetweenTheCheckAndTheWriteOfAKeptDeletionIsNotWrittenOver() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		workspace.store.fileProbe = Self.probeChangingBeforeTheSecondCheck {
			try TestSupport.write("theirs\n", to: "doc.txt", in: directory)
		}

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
	}

	// MARK: - What must keep working

	@Test func aSymlinkThatWasThereAtOpenStillReachesItsTarget() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let target = try TestSupport.write("old\n", to: "target.txt", in: directory)
		let link = directory.appendingPathComponent("link.txt")
		try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: link))
		try Self.edit(buffer, to: "first\n")
		try buffer.save()
		// A second save: the first replaced the target's inode, and the new one was recorded.
		try Self.edit(buffer, to: "second\n")
		try buffer.save()

		#expect(try Self.read(target) == "second\n")
		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
		#expect(!buffer.isDirty)
	}

	@Test func anOrdinaryFileSavesAgainAndAgain() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		for text in ["two\n", "three\n", "four\n"] {
			try Self.edit(buffer, to: text)
			try buffer.save()
			#expect(try Self.read(document) == text)
			#expect(!buffer.isDirty)
		}
	}

	@Test func aKeptDeletedFileIsRecreatedBySave() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		#expect(buffer.fileStatus == .deleted)

		try buffer.save()

		#expect(try Self.read(document) == "one\n")
		#expect(!buffer.isDirty)
	}

	@Test func saveAsOntoAnotherPathNeverAsks() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)
		let elsewhere = directory.appendingPathComponent("elsewhere.txt")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		try TestSupport.write("replaced\n", to: "doc.txt", in: directory)
		try Self.edit(buffer, to: "mine\n")

		try buffer.save(to: elsewhere)

		#expect(try Self.read(elsewhere) == "mine\n")
		#expect(try Self.read(document) == "replaced\n")
		// The buffer is now bound to the file it saved, so the next Save writes there.
		try Self.edit(buffer, to: "mine again\n")
		try buffer.save()
		#expect(try Self.read(elsewhere) == "mine again\n")
	}

	// MARK: - An editor-style atomic replacement by the same user (MAC-SAVE-2)

	/// Another program writes a new file and renames it over the path: a new inode. MAC-SAVE-2 asks
	/// before saving over a changed file, so Save does not write and VIEW-EXT-1's question is asked.
	/// *No* keeps the edits and the next Save asks again; *Yes* reloads and Save works again.
	@Test func anAtomicReplacementIsAnExternalChangeAtSave() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")

		let fresh = try TestSupport.write("theirs\n", to: "doc.txt.new", in: directory)
		#expect(rename(fresh.path, document.path) == 0)

		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")

		decisions.reloadAnswer = false
		var askedInsideTheGate = false
		decisions.whileAsking = { askedInsideTheGate = workspace.isAsking }
		await workspace.withPromptGate { await workspace.reactToChangeFoundBySave(buffer) }
		#expect(decisions.reloadCalls.count == 1)
		#expect(askedInsideTheGate)
		#expect(buffer.isDirty)
		#expect(buffer.text == Data("mine\n".utf8))

		// The identity did not move: the next Save asks again rather than writing.
		#expect(throws: BufferError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")

		decisions.reloadAnswer = true
		await workspace.withPromptGate { await workspace.reactToChangeFoundBySave(buffer) }
		#expect(decisions.reloadCalls.count == 2)
		#expect(buffer.text == Data("theirs\n".utf8))
		try Self.edit(buffer, to: "after reload\n")
		try buffer.save()
		#expect(try Self.read(document) == "after reload\n")
	}
}
