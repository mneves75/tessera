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

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(!FileManager.default.fileExists(atPath: planted.path))
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
	}

	// MARK: - A change while the bytes are staged

	@Test func aReplacementWhileTheBytesAreStagedIsNotWrittenOver() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			guard step == .staged else { return }
			let fresh = try TestSupport.write("theirs\n", to: "doc.txt.new", in: directory)
			try #require(rename(fresh.path, document.path) == 0)
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])
	}

	@Test func aFileCreatedWhileTheBytesOfAKeptDeletionAreStagedIsNotWrittenOver() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("one\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		workspace.store.ioStep = { step in
			guard step == .staged else { return }
			try TestSupport.write("theirs\n", to: "doc.txt", in: directory)
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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

		try buffer.save(to: elsewhere, binding: .destination(elsewhere))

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

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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
		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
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

	// MARK: - Hardening K7: a writer that cannot be raced
	//
	// Another program is played through the store's one seam, called at each named step of a load or
	// a save, never by timing.

	/// The entries a save created in `directory` (the staging directory, or an old writer's temporary
	/// file), named by Tessera's prefix.
	private static func savesOwnEntries(in directory: URL) throws -> [String] {
		try FileManager.default.contentsOfDirectory(atPath: directory.path)
			.filter { $0.hasPrefix(".tessera-") }.sorted()
	}

	/// Finding 1: the target is swapped for a link to another file before the save resolves the path,
	/// then restored before the write. The other file is never written.
	@Test func aTargetSwappedThenRestoredBeforeTheWriteIsNeverWritten() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let shared = directory.appendingPathComponent("shared", isDirectory: true)
		let other = directory.appendingPathComponent("private", isDirectory: true)
		try FileManager.default.createDirectory(at: shared, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: shared)
		let unrelated = try TestSupport.write("private\n", to: "secret.txt", in: other)
		let aside = shared.appendingPathComponent("doc.aside")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			switch step {
			case .resolving:
				try #require(rename(document.path, aside.path) == 0)
				try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)
			case .staged:
				try #require(unlink(document.path) == 0)
				try #require(rename(aside.path, document.path) == 0)
			default:
				break
			}
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(unrelated) == "private\n")
		#expect(buffer.isDirty)
	}

	/// Finding 2: whoever controls the folder renames the save's own entry aside and puts one of their
	/// own, with other bytes, at its name. The bytes that become the file are the document's.
	@Test func theStagedBytesCannotBeSubstitutedByName() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		var substituted: [String] = []
		workspace.store.ioStep = { step in
			guard step == .staged else { return }
			for name in try Self.savesOwnEntries(in: directory) {
				let entry = directory.appendingPathComponent(name)
				let moved = directory.appendingPathComponent(name + ".moved")
				var isDirectory: ObjCBool = false
				_ = FileManager.default.fileExists(atPath: entry.path, isDirectory: &isDirectory)
				try #require(rename(entry.path, moved.path) == 0)
				if isDirectory.boolValue {
					try FileManager.default.createDirectory(at: entry, withIntermediateDirectories: false)
					for child in try FileManager.default.contentsOfDirectory(atPath: moved.path) {
						try TestSupport.write("substituted\n", to: child, in: entry)
					}
				} else {
					try TestSupport.write("substituted\n", to: name, in: directory)
				}
				substituted.append(name)
			}
		}

		try buffer.save()

		#expect(substituted.count == 1)
		#expect(try Self.read(document) == "mine\n")
		#expect(!buffer.isDirty)
	}

	/// Finding 3: the folder's ACL hands every new item a read entry. At the moment the bytes are
	/// durable, the save's only entry in the folder is a directory of this user's, mode 0700, with an
	/// empty ACL, and the file inside it has an empty ACL too: nobody else can look its name up, so no
	/// reader can open it (a second identity is not available to the tests; this is the spec's
	/// fallback proof).
	@Test func aReaderTheFolderACLWouldAdmitCannotReachTheStagedBytes() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		try TestSupport.addACL(
			"everyone allow read,list,search,readattr,readextattr,file_inherit,directory_inherit",
			to: directory)
		// The positive control: an item created here the ordinary way does inherit the entry.
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		#expect(try TestSupport.aclEntryCount(atPath: document.path) == 1)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		struct Seen: Equatable {
			var isDirectory: Bool
			var owner: uid_t
			var mode: mode_t
			var aclEntries: Int
			var children: [String: Int]
		}
		var seen: [Seen] = []
		workspace.store.ioStep = { step in
			guard step == .staged else { return }
			for name in try Self.savesOwnEntries(in: directory) {
				let entry = directory.appendingPathComponent(name)
				var info = stat()
				try #require(lstat(entry.path, &info) == 0)
				let isDirectory = (info.st_mode & S_IFMT) == S_IFDIR
				var children: [String: Int] = [:]
				if isDirectory {
					for child in try FileManager.default.contentsOfDirectory(atPath: entry.path) {
						children[child] = try TestSupport.aclEntryCount(
							atPath: entry.appendingPathComponent(child).path)
					}
				}
				seen.append(
					Seen(
						isDirectory: isDirectory, owner: info.st_uid, mode: info.st_mode & 0o7777,
						aclEntries: try TestSupport.aclEntryCount(atPath: entry.path),
						children: children))
			}
		}

		try buffer.save()

		#expect(seen == [Seen(isDirectory: true, owner: getuid(), mode: 0o700, aclEntries: 0, children: ["doc": 0])])
		#expect(try Self.read(document) == "mine\n")
		// The file gets the original's ACL back, as it gets its mode (ENC-EX-3).
		#expect(try TestSupport.aclEntryCount(atPath: document.path) == 1)
		#expect(try Self.savesOwnEntries(in: directory).isEmpty)
	}

	/// Finding 4, at load: the path is swapped for a link to another file right after the bytes were
	/// read. The buffer holds the first file's bytes, so it is bound to that file, and Save refuses.
	@Test func theBindingComesFromTheDescriptorThatReadTheBytes() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let unrelated = try TestSupport.write("private\n", to: "secret.txt", in: directory)

		let workspace = try TestSupport.workspace()
		var swapped = false
		workspace.store.ioStep = { step in
			guard step == .read, !swapped else { return }
			swapped = true
			try FileManager.default.removeItem(at: document)
			try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)
		}
		let buffer = try #require(await workspace.open(url: document))
		#expect(swapped)
		#expect(buffer.text == Data("opened\n".utf8))
		try Self.edit(buffer, to: "mine\n")

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(unrelated) == "private\n")
		#expect(buffer.isDirty)
	}

	/// Finding 4, after a save: the path is swapped for a link the moment the save put the file in
	/// place. The buffer stays bound to the file it wrote, so the next Save refuses.
	@Test func aSaveBindsToTheFileItWroteNotToWhatThePathNamesAfterwards() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let unrelated = try TestSupport.write("private\n", to: "secret.txt", in: directory)
		let aside = directory.appendingPathComponent("doc.aside")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "first\n")
		var swapped = false
		workspace.store.ioStep = { step in
			guard step == .written, !swapped else { return }
			swapped = true
			try #require(rename(document.path, aside.path) == 0)
			try FileManager.default.createSymbolicLink(at: document, withDestinationURL: unrelated)
		}
		try buffer.save()
		#expect(swapped)
		#expect(try Self.read(aside) == "first\n")
		try Self.edit(buffer, to: "second\n")

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(unrelated) == "private\n")
		#expect(buffer.isDirty)
	}

	/// The swap itself finds another file: a racer renamed theirs over the path after every check.
	/// The swap is undone, their file is back at the path untouched, and the buffer stays dirty.
	@Test func aSwapThatTakesOutAnotherFileIsUndone() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			guard step == .swap else { return }
			let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
			try #require(rename(racer.path, document.path) == 0)
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.isDirty)
		#expect(buffer.fileStatus == .modified)
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])
	}

	/// A volume without the swap (FAT, ExFAT, some network volumes) answers ENOTSUP: the save checks
	/// the name once more through the folder's descriptor and renames. A file that changed by then is
	/// refused; an unchanged one is saved, and the next Save works too.
	@Test func aVolumeWithoutTheSwapSavesThroughTheCheckedRename() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		var racing = true
		workspace.store.ioStep = { step in
			guard step == .swap else { return }
			if racing {
				let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
				try #require(rename(racer.path, document.path) == 0)
			}
			throw POSIXError(.ENOTSUP)
		}
		try Self.edit(buffer, to: "mine\n")
		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])

		// Yes to the reload, then two saves on the same volume.
		try buffer.reload(options: workspace.store.loadOptions, forcedCodePage: -1, autodetect: true)
		racing = false
		for text in ["mine\n", "again\n"] {
			try Self.edit(buffer, to: text)
			try buffer.save()
			#expect(try Self.read(document) == text)
			#expect(!buffer.isDirty)
		}
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])
	}

	/// The same volume, a kept deletion: no exclusive rename either, so the name is checked to be
	/// still free and the file is created.
	@Test func aVolumeWithoutTheSwapRecreatesAKeptDeletion() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try FileManager.default.removeItem(at: document)
		#expect(buffer.checkFileState())
		workspace.store.ioStep = { step in
			if step == .swap { throw POSIXError(.ENOTSUP) }
		}

		try buffer.save()

		#expect(try Self.read(document) == "opened\n")
		#expect(!buffer.isDirty)
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])
	}
}
