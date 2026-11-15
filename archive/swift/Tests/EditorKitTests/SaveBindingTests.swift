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
	/// empty ACL: nobody else can look its name up, so no reader can open the file inside it (a second
	/// identity is not available to the tests; this is the spec's fallback proof). The file inside
	/// already carries the original's ACL, its one inherited entry, which K10 sets before the bytes.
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

		#expect(seen == [Seen(isDirectory: true, owner: getuid(), mode: 0o700, aclEntries: 0, children: ["doc": 1])])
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

	// MARK: - Hardening K7.1: the correction after the review of 18bb78d

	/// F1: the document's folder is swapped, before the save resolves the path, for another folder
	/// holding a hard link to the bound file (renamed into place, or a link put at its name). The
	/// file there has the bound identity, but the folder does not: nothing is written to it.
	@Test(arguments: [false, true])
	func aParentSwappedForOneHoldingAHardLinkIsNotWritten(linked: Bool) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let folder = directory.appendingPathComponent("D", isDirectory: true)
		let other = directory.appendingPathComponent("E", isDirectory: true)
		let aside = directory.appendingPathComponent("D.aside", isDirectory: true)
		try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: folder)
		try #require(link(document.path, other.appendingPathComponent("doc.txt").path) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			guard step == .resolving else { return }
			try #require(rename(folder.path, aside.path) == 0)
			if linked {
				try FileManager.default.createSymbolicLink(at: folder, withDestinationURL: other)
			} else {
				try #require(rename(other.path, folder.path) == 0)
			}
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		let alias = (linked ? other : folder).appendingPathComponent("doc.txt")
		#expect(try Self.read(alias) == "opened\n")
		#expect(try Self.read(aside.appendingPathComponent("doc.txt")) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// F1's second form: Save As to a name with no file, then the folder the panel approved is
	/// swapped for another one where the name is free too. The file is created in neither.
	@Test func aSaveAsParentSwappedAfterThePanelReturnedIsNotWritten() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let approved = directory.appendingPathComponent("P", isDirectory: true)
		let other = directory.appendingPathComponent("Q", isDirectory: true)
		let aside = directory.appendingPathComponent("P.aside", isDirectory: true)
		try FileManager.default.createDirectory(at: approved, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let destination = approved.appendingPathComponent("new.txt")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		let binding = try FileBinding.destination(destination)
		workspace.store.ioStep = { step in
			guard step == .resolving else { return }
			try #require(rename(approved.path, aside.path) == 0)
			try #require(rename(other.path, approved.path) == 0)
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: destination.path)) {
			try buffer.save(to: destination, binding: binding)
		}
		#expect(try FileManager.default.contentsOfDirectory(atPath: approved.path).isEmpty)
		#expect(try FileManager.default.contentsOfDirectory(atPath: aside.path).isEmpty)
		#expect(buffer.isDirty)
		#expect(buffer.fileURL == document.standardizedFileURL)
	}

	/// F2: right after the staging directory is created, whoever controls the folder renames it aside
	/// and puts at its name a directory of this user's that already holds a `doc`. The save fails
	/// before it changes anything there: the file is not deleted and the mode is not touched.
	@Test func aStagingNameSubstitutedWithAnOwnersFullDirectoryLosesNothing() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let vault = directory.appendingPathComponent("vault", isDirectory: true)
		try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: false)
		try TestSupport.write("precious\n", to: "doc", in: vault)
		try #require(chmod(vault.path, 0o750) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		var stagingName: String?
		workspace.store.ioStep = { step in
			guard step == .stagingCreated, stagingName == nil else { return }
			let name = try #require(try Self.savesOwnEntries(in: directory).first)
			stagingName = name
			let entry = directory.appendingPathComponent(name)
			try #require(rename(entry.path, entry.path + ".moved") == 0)
			try #require(rename(vault.path, entry.path) == 0)
		}

		#expect(throws: (any Error).self) {
			try buffer.save()
		}
		let substituted = directory.appendingPathComponent(try #require(stagingName))
		#expect(try Self.read(substituted.appendingPathComponent("doc")) == "precious\n")
		var info = stat()
		#expect(stat(substituted.path, &info) == 0)
		#expect(info.st_mode & 0o7777 == 0o750)
		#expect(try Self.read(document) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// F3: the swap finds another file, and before it is undone the original is put back at the path.
	/// The undo then takes the original out: it is kept, in the staging directory, and the error
	/// names where.
	@Test func anUndoAfterASecondChangeKeepsTheOriginalAndNamesIt() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let aside = directory.appendingPathComponent("doc.aside")
		let mineAside = directory.appendingPathComponent("mine.aside")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			switch step {
			case .swap:
				try #require(rename(document.path, aside.path) == 0)
				let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
				try #require(rename(racer.path, document.path) == 0)
			case .undoing:
				try #require(rename(document.path, mineAside.path) == 0)
				try #require(rename(aside.path, document.path) == 0)
			default:
				break
			}
		}

		var thrown: (any Error)?
		do {
			try buffer.save()
		} catch {
			thrown = error
		}
		#expect(try Self.read(document) == "theirs\n")
		let kept = try Self.savesOwnEntries(in: directory).map {
			directory.appendingPathComponent($0).appendingPathComponent("doc")
		}
		#expect(try kept.map(Self.read) == ["opened\n"])
		#expect(buffer.isDirty)
		// The error names the real path (`resolvingSymlinksInPath` would drop `/private`).
		let keptEntry = try #require(kept.first)
		let resolved = try #require(realpath(keptEntry.path, nil))
		defer { free(resolved) }
		let keptPath = String(cString: resolved)
		#expect(
			thrown as? DocumentIOError
				== .fileChangedOnDiskKeptAside(path: document.path, keptAt: keptPath))
	}

	/// Snapshot restore binds to what the path names at restore (a file, or nothing): a file put
	/// there afterwards is a change, so Save asks instead of writing.
	@Test(arguments: [false, true])
	func aSnapshotRestoredOntoAPathThatThenChangesIsNotWrittenOver(absentAtRestore: Bool) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = directory.appendingPathComponent("doc.txt")
		if !absentAtRestore {
			try TestSupport.write("on disk\n", to: "doc.txt", in: directory)
		}

		let workspace = try TestSupport.workspace()
		let buffer = try workspace.store.openBuffer(
			url: document, contents: Data("payload\n".utf8), options: workspace.store.loadOptions)
		let fresh = try TestSupport.write("theirs\n", to: "doc.new", in: directory)
		try #require(rename(fresh.path, document.path) == 0)
		if absentAtRestore {
			// A restore onto nothing reads as a read-only file, which Save routes to Save As; the
			// activation check that finds the file lifts that, without moving the binding.
			_ = buffer.checkFileState()
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.fileStatus == .modified)
	}

	/// F5 and K7.2 N2: the original's group cannot be kept (EPERM: the user left that group), so the
	/// staged file keeps the folder's group. Group and other bits both go: a 0604 original excluded
	/// its group's members, who would otherwise read the file through "other" once the group is the
	/// folder's.
	@Test func aGroupThatCannotBeKeptLeavesTheOwnerOnly() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("old\n", to: "doc.txt", in: directory)
		try #require(chmod(document.path, 0o604) == 0)
		// The original's group differs from the folder's, as it does when the group was refused.
		var folderInfo = stat()
		try #require(stat(directory.path, &folderInfo) == 0)
		var groups = [gid_t](repeating: 0, count: 64)
		let groupCount = Int(getgroups(Int32(groups.count), &groups))
		let group = try #require(groups.prefix(max(groupCount, 0)).first { $0 != folderInfo.st_gid })
		try #require(chown(document.path, uid_t.max, group) == 0)

		try DocumentIO.save(
			documentBytes: Data("new\n".utf8), uniMode: .utf8NoBOM, codePage: -1, to: document,
			step: { if $0 == .group { throw POSIXError(.EPERM) } })

		var info = stat()
		try #require(stat(document.path, &info) == 0)
		#expect(info.st_mode & 0o777 == 0o600)
		#expect(info.st_gid == folderInfo.st_gid)
		#expect(try Self.read(document) == "new\n")
	}

	// MARK: - Hardening K7.2: the round after the review of 9feefe4

	/// N1: in the bound folder, a hard link `q` to the bound file. Before the save resolves the path,
	/// `p` is swapped for a link to `q`; once resolution has named `q`, `p` is put back. Folder and
	/// file identities both match, but the name is not the bound one: nothing is written, at either
	/// name.
	@Test func aSameFolderHardLinkAliasIsNotWritten() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "p", in: directory)
		let alias = directory.appendingPathComponent("q")
		let aside = directory.appendingPathComponent("p.aside")
		try #require(link(document.path, alias.path) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			switch step {
			case .resolving:
				try #require(rename(document.path, aside.path) == 0)
				try FileManager.default.createSymbolicLink(at: document, withDestinationURL: alias)
			case .resolved:
				try #require(unlink(document.path) == 0)
				try #require(rename(aside.path, document.path) == 0)
			default:
				break
			}
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "opened\n")
		#expect(try Self.read(alias) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// N1 for a Save As destination: the same alias, after the panel returned.
	@Test func aSaveAsDestinationAliasedAfterThePanelReturnedIsNotWritten() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let destination = try TestSupport.write("there\n", to: "p", in: directory)
		let alias = directory.appendingPathComponent("q")
		let aside = directory.appendingPathComponent("p.aside")
		try #require(link(destination.path, alias.path) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		let binding = try FileBinding.destination(destination)
		workspace.store.ioStep = { step in
			switch step {
			case .resolving:
				try #require(rename(destination.path, aside.path) == 0)
				try FileManager.default.createSymbolicLink(at: destination, withDestinationURL: alias)
			case .resolved:
				try #require(unlink(destination.path) == 0)
				try #require(rename(aside.path, destination.path) == 0)
			default:
				break
			}
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: destination.path)) {
			try buffer.save(to: destination, binding: binding)
		}
		#expect(try Self.read(destination) == "there\n")
		#expect(try Self.read(alias) == "there\n")
		#expect(buffer.fileURL == document.standardizedFileURL)
	}

	/// N4: on a volume that ignores ownership, the private staging directory isolates nothing, so the
	/// save takes the path of a volume without the swap: the name is checked, then renamed over. A
	/// file swapped in before that is refused by the check, never swapped out and back.
	@Test func aVolumeThatIgnoresOwnershipSavesThroughTheCheckedRename() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		var racing = true
		var undone = false
		workspace.store.ioStep = { step in
			switch step {
			case .volume:
				throw POSIXError(.ENOTSUP)
			case .swap where racing:
				let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
				try #require(rename(racer.path, document.path) == 0)
			case .undoing:
				undone = true
			default:
				break
			}
		}
		try Self.edit(buffer, to: "mine\n")
		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(!undone)
		#expect(try Self.read(document) == "theirs\n")
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["doc.txt"])

		// Unraced, the same volume saves.
		try buffer.reload(options: workspace.store.loadOptions, forcedCodePage: -1, autodetect: true)
		racing = false
		try Self.edit(buffer, to: "mine\n")
		try buffer.save()
		#expect(try Self.read(document) == "mine\n")
		#expect(!buffer.isDirty)
	}

	// MARK: - Hardening K9: a kept deletion is recreated owner-only

	/// K9 (supersedes K8 N6): a file renamed away, kept, then saved, comes back with only the owner's
	/// bits of the mode it last had: renaming a file away gives no one access to its next version.
	@Test(arguments: [
		(mode_t(0o600), mode_t(0o600)), (mode_t(0o660), mode_t(0o600)), (mode_t(0o644), mode_t(0o600)),
		(mode_t(0o755), mode_t(0o700)), (mode_t(0o640), mode_t(0o600)),
	])
	func aKeptDeletionComesBackOwnerOnly(mode: mode_t, expected: mode_t) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("private\n", to: "doc.txt", in: directory)
		try #require(chmod(document.path, mode) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try #require(rename(document.path, directory.appendingPathComponent("doc.aside").path) == 0)
		#expect(buffer.checkFileState())
		#expect(buffer.fileStatus == .deleted)
		try Self.edit(buffer, to: "private + edit\n")

		try buffer.save()

		var info = stat()
		try #require(stat(document.path, &info) == 0)
		#expect(info.st_mode & 0o777 == expected)
		#expect(try Self.read(document) == "private + edit\n")
		#expect(!buffer.isDirty)
	}

	/// K9, group: a 0640 file in a group other than the folder's comes back 0600 in the folder's
	/// group, as a new file would; the group is never changed, so the `.group` step never runs.
	@Test func aKeptDeletionComesBackInTheFoldersGroup() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("private\n", to: "doc.txt", in: directory)
		var folderInfo = stat()
		try #require(stat(directory.path, &folderInfo) == 0)
		var groups = [gid_t](repeating: 0, count: 64)
		let groupCount = Int(getgroups(Int32(groups.count), &groups))
		let group = try #require(groups.prefix(max(groupCount, 0)).first { $0 != folderInfo.st_gid })
		try #require(chown(document.path, uid_t.max, group) == 0)
		try #require(chmod(document.path, 0o640) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try #require(rename(document.path, directory.appendingPathComponent("doc.aside").path) == 0)
		#expect(buffer.checkFileState())
		try Self.edit(buffer, to: "private + edit\n")
		var groupSteps = 0
		workspace.store.ioStep = { if $0 == .group { groupSteps += 1 } }

		try buffer.save()

		var info = stat()
		try #require(stat(document.path, &info) == 0)
		#expect(info.st_mode & 0o777 == 0o600)
		#expect(info.st_gid == folderInfo.st_gid)
		#expect(groupSteps == 0)
	}

	/// K9, G2: a `chmod 0600` made after the file was loaded is not in the cached permissions; the
	/// kept deletion still comes back 0600, not the cached 0644.
	@Test func aKeptDeletionNarrowedAfterLoadingComesBackOwnerOnly() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("private\n", to: "doc.txt", in: directory)
		try #require(chmod(document.path, 0o644) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try #require(chmod(document.path, 0o600) == 0)
		try #require(rename(document.path, directory.appendingPathComponent("doc.aside").path) == 0)
		#expect(buffer.checkFileState())
		try Self.edit(buffer, to: "private + edit\n")

		try buffer.save()

		var info = stat()
		try #require(stat(document.path, &info) == 0)
		#expect(info.st_mode & 0o777 == 0o600)
		#expect(try Self.read(document) == "private + edit\n")
	}

	/// K9, G1: a 0644 file whose ACL denied `nobody` reading comes back 0600 with no ACL entries: the
	/// deny entry is not restored, and the mode is what keeps other users out.
	@Test func aKeptDeletionWhoseACLDeniedAReaderComesBackOwnerOnly() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("private\n", to: "doc.txt", in: directory)
		try #require(chmod(document.path, 0o644) == 0)
		// The built-in `nobody` user, by its fixed UUID.
		let acl = try #require(
			acl_from_text("!#acl 1\nuser:FFFFEEEE-DDDD-CCCC-BBBB-AAAAFFFFFFFE:nobody:-2:deny:read\n"))
		defer { acl_free(UnsafeMutableRawPointer(acl)) }
		if acl_set_file(document.path, ACL_TYPE_EXTENDED, acl) != 0 {
			let error = errno
			try #require(error == ENOTSUP, "acl_set_file: \(String(cString: strerror(error)))")
			Issue.record("Skipped: the volume has no ACLs (ENOTSUP)", severity: .warning)
			return
		}
		try #require(try TestSupport.aclEntryCount(atPath: document.path) == 1)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try #require(rename(document.path, directory.appendingPathComponent("doc.aside").path) == 0)
		#expect(buffer.checkFileState())
		try Self.edit(buffer, to: "private + edit\n")

		try buffer.save()

		var info = stat()
		try #require(stat(document.path, &info) == 0)
		#expect(info.st_mode & 0o777 == 0o600)
		#expect(try TestSupport.aclEntryCount(atPath: document.path) == 0)
		#expect(try Self.read(document) == "private + edit\n")
	}

	/// K10, N4: on a volume that ignores ownership only an ACL keeps another user out, so the original's
	/// ACL is on the staged file before its bytes. At the `.staged` step (bytes written, metadata not
	/// yet copied) the staged file already carries the original's deny entry.
	@Test func theOriginalsACLIsOnTheStagedFileBeforeItsBytes() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("private\n", to: "doc.txt", in: directory)
		let acl = try #require(
			acl_from_text("!#acl 1\nuser:FFFFEEEE-DDDD-CCCC-BBBB-AAAAFFFFFFFE:nobody:-2:deny:read\n"))
		defer { acl_free(UnsafeMutableRawPointer(acl)) }
		if acl_set_file(document.path, ACL_TYPE_EXTENDED, acl) != 0 {
			let error = errno
			try #require(error == ENOTSUP, "acl_set_file: \(String(cString: strerror(error)))")
			Issue.record("Skipped: the volume has no ACLs (ENOTSUP)", severity: .warning)
			return
		}

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "private + edit\n")
		var stagedEntries: [Int] = []
		workspace.store.ioStep = { step in
			guard step == .staged else { return }
			for name in try FileManager.default.contentsOfDirectory(atPath: directory.path)
			where name.hasPrefix(".tessera-") {
				let staged = directory.appendingPathComponent(name).appendingPathComponent("doc").path
				stagedEntries.append(try TestSupport.aclEntryCount(atPath: staged))
			}
		}

		try buffer.save()

		#expect(stagedEntries == [1])
		#expect(try TestSupport.aclEntryCount(atPath: document.path) == 1)
		#expect(try Self.read(document) == "private + edit\n")
	}

	// MARK: - Hardening K8: the correction after the third verification

	/// N5: the bound name is compared as bytes. The file is renamed to a spelling of its name that is
	/// canonically equivalent but differs in bytes (precomposed é to e + combining acute); a Swift
	/// `String` comparison calls the two equal. APFS keeps the new bytes, so the save sees another
	/// name: nothing is written.
	@Test func aNameRespelledWithEquivalentButDifferentBytesIsAChange() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let composed = "caf\u{E9}.txt"
		let decomposed = "cafe\u{301}.txt"
		// Foundation decomposes every file URL's path, so the composed name is created and renamed
		// through plain strings and POSIX; the buffer opens it through a URL, as the app does.
		let composedPath = directory.path + "/" + composed
		let document = URL(fileURLWithPath: composedPath)
		let descriptor = open(composedPath, O_CREAT | O_EXCL | O_WRONLY, 0o644)
		try #require(descriptor >= 0)
		try #require(write(descriptor, "opened\n", 7) == 7)
		close(descriptor)
		// A volume that normalizes names would make this test prove nothing: it must fail loudly.
		func listed() throws -> [[UInt8]] {
			try FileManager.default.contentsOfDirectory(atPath: directory.path).map { Array($0.utf8) }
		}
		try #require(try listed() == [Array(composed.utf8)])

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		try #require(rename(composedPath, directory.path + "/" + decomposed) == 0)
		try #require(try listed() == [Array(decomposed.utf8)])

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// Only "no such file" at the final name reads as absent (F4): a name longer than NAME_MAX passes
	/// `openFolder`, then `fstatat` answers ENAMETOOLONG, and the destination is refused there rather
	/// than approved as absent and left to fail later (DocumentIO.swift `FileBinding.destination`).
	@Test func aDestinationThatCannotBeCheckedIsRefusedNotTakenAsAbsent() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let destination = directory.appendingPathComponent(String(repeating: "a", count: Int(NAME_MAX) + 1))

		#expect(
			throws: DocumentIOError.writeFailed(
				path: destination.path, reason: String(cString: strerror(ENAMETOOLONG)))
		) {
			try FileBinding.destination(destination)
		}
	}

	// MARK: - Hardening K7: protections pinned one at a time
	//
	// Each of these protections was removed alone at `v0.2.2` and no test failed
	// (docs/specs/hardening/spec.md, K7, K7.1).

	/// K7 step 3: the staging directory is opened without following. A link put at its name right
	/// after `mkdirat`, to an empty folder of this user's, is refused, and nothing happens in that
	/// folder: its mode is not narrowed and nothing is staged there.
	@Test func aLinkSwappedInAtTheStagingNameIsNotFollowed() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let elsewhere = directory.appendingPathComponent("elsewhere", isDirectory: true)
		try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: false)
		try #require(chmod(elsewhere.path, 0o755) == 0)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		var planted = false
		workspace.store.ioStep = { step in
			guard step == .stagingCreated, !planted else { return }
			planted = true
			let entry = directory.appendingPathComponent(try #require(try Self.savesOwnEntries(in: directory).first))
			try #require(rename(entry.path, entry.path + ".moved") == 0)
			try FileManager.default.createSymbolicLink(at: entry, withDestinationURL: elsewhere)
		}

		var thrown: (any Error)?
		do {
			try buffer.save()
		} catch {
			thrown = error
		}
		#expect(planted)
		guard case let .writeFailed(_, reason) = thrown as? DocumentIOError else {
			Issue.record("expected writeFailed, got \(String(describing: thrown))")
			return
		}
		#expect(reason == "the staging directory was replaced")
		var info = stat()
		try #require(stat(elsewhere.path, &info) == 0)
		#expect(info.st_mode & 0o7777 == 0o755)
		#expect(try FileManager.default.contentsOfDirectory(atPath: elsewhere.path).isEmpty)
		#expect(try Self.read(document) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// K7 step 4: the entry at the name must be the bound file before anything is staged. A file
	/// renamed over the path is a change, reported as one even when that file is read-only: the
	/// user is asked about the change (VIEW-EXT-1), not told the file is read-only. Without this
	/// check the swap's own verification still refuses a writable replacement.
	@Test func aReadOnlyFileRenamedOverThePathIsAChangeNotAReadOnlyFile() async throws {
		// Root passes permission checks whatever the mode bits say, and this fixture needs them to bind.
		try #require(geteuid() != 0, "the fixture needs a 0444 replacement to refuse this user's write; under root the removal would pass")
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		let fresh = try TestSupport.write("theirs\n", to: "doc.txt.new", in: directory)
		try #require(chmod(fresh.path, 0o444) == 0)
		try #require(rename(fresh.path, document.path) == 0)

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "theirs\n")
		#expect(buffer.isDirty)
	}

	/// K7 step 4: the entry at the name is opened without following. A link put there after the
	/// save resolved the path, leading to the bound file itself (moved away, now read-only), is a
	/// change: it is not followed to the file it leads to and reported as that file's state.
	/// Without this flag the swap's own verification still refuses a link to a writable file.
	@Test func aLinkPutAtTheNameAfterResolutionIsAChangeNotTheFileItLeadsTo() async throws {
		// Root passes permission checks whatever the mode bits say, and this fixture needs them to bind.
		try #require(geteuid() != 0, "the fixture needs a 0444 target to refuse this user's write; under root the removal would pass")
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let elsewhere = directory.appendingPathComponent("elsewhere", isDirectory: true)
		try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: false)
		let moved = elsewhere.appendingPathComponent("doc.txt")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			guard step == .resolved else { return }
			try #require(rename(document.path, moved.path) == 0)
			try #require(chmod(moved.path, 0o444) == 0)
			try FileManager.default.createSymbolicLink(at: document, withDestinationURL: moved)
		}

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: document.path) == moved.path)
		#expect(try Self.read(moved) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// K7.1 F1, at load: the folder is swapped, right after the bytes were read, for another one
	/// holding a hard link to the file. The binding keeps the folder the file was read from, so Save
	/// does not write into the other one.
	@Test func theFolderInTheBindingIsTheOneTheFileWasReadFrom() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let folder = directory.appendingPathComponent("D", isDirectory: true)
		let other = directory.appendingPathComponent("E", isDirectory: true)
		let aside = directory.appendingPathComponent("D.aside", isDirectory: true)
		try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: folder)
		try #require(link(document.path, other.appendingPathComponent("doc.txt").path) == 0)

		let workspace = try TestSupport.workspace()
		var swapped = false
		workspace.store.ioStep = { step in
			guard step == .read, !swapped else { return }
			swapped = true
			try #require(rename(folder.path, aside.path) == 0)
			try #require(rename(other.path, folder.path) == 0)
		}
		let buffer = try #require(await workspace.open(url: document))
		#expect(swapped)
		try Self.edit(buffer, to: "mine\n")

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try buffer.save()
		}
		#expect(try Self.read(document) == "opened\n")
		#expect(try Self.read(aside.appendingPathComponent("doc.txt")) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// K7.1 F2: cleanup removes `doc` only when it is the save's own. Here the swap fails after
	/// another program put its own `doc` in the staging directory (possible where the volume ignores
	/// ownership); that file is still there afterwards.
	@Test func aFailedSaveLeavesAStagedEntryThatIsNotItsOwn() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		var planted: URL?
		workspace.store.ioStep = { step in
			guard step == .swap else { return }
			let stage = directory.appendingPathComponent(try #require(try Self.savesOwnEntries(in: directory).first))
			let theirs = try TestSupport.write("theirs\n", to: "theirs.new", in: stage)
			let doc = stage.appendingPathComponent("doc")
			try #require(rename(theirs.path, doc.path) == 0)
			planted = doc
			throw POSIXError(.EIO)
		}

		#expect(
			throws: DocumentIOError.writeFailed(path: document.path, reason: String(cString: strerror(EIO)))
		) {
			try buffer.save()
		}
		#expect(try Self.read(try #require(planted)) == "theirs\n")
		#expect(try Self.read(document) == "opened\n")
		#expect(buffer.isDirty)
	}

	/// K7.1 F4: a snapshot restored where the path cannot be looked up (its folder is gone) binds "no
	/// file, folder unknown", so a folder and file found there later are a change, not a place to
	/// write.
	@Test func aSnapshotRestoredWhereThePathCannotBeLookedUpTakesALaterFileAsAChange() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let folder = directory.appendingPathComponent("gone", isDirectory: true)
		let document = folder.appendingPathComponent("doc.txt")

		let loaded = try DocumentIO.load(data: Data("payload\n".utf8), url: document)
		#expect(loaded.binding == .absent(folder: nil, previous: nil))
		try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
		try TestSupport.write("theirs\n", to: "doc.txt", in: folder)

		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try DocumentIO.writeAtomically(Data("payload\n".utf8), to: document, binding: loaded.binding)
		}
		#expect(try Self.read(document) == "theirs\n")
	}

	/// K7.1 F4: a destination whose folder cannot be opened (the name above it is a regular file) is
	/// refused when the panel returns, never taken as "no file, folder unknown".
	@Test func aDestinationWhoseFolderCannotBeOpenedIsRefused() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let notAFolder = try TestSupport.write("a file\n", to: "file.txt", in: directory)
		let destination = notAFolder.appendingPathComponent("new.txt")

		#expect(
			throws: DocumentIOError.writeFailed(
				path: destination.path, reason: String(cString: strerror(ENOTDIR)))
		) {
			try FileBinding.destination(destination)
		}
	}

	/// K7.1 F3: the swap takes out another file, and before it is undone that file is moved away and
	/// the save's own file is put into the staging directory, so the path names nothing and the undo
	/// fails. The staged file is kept, and the path the error names holds the saved bytes
	/// (docs/spec/03-editing.md, VIEW-EXT-1's limits).
	@Test func anUndoThatFindsNothingAtThePathKeepsTheSavedBytesWhereTheErrorSays() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let racerAside = directory.appendingPathComponent("racer.aside")

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: document))
		try Self.edit(buffer, to: "mine\n")
		workspace.store.ioStep = { step in
			switch step {
			case .swap:
				let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
				try #require(rename(racer.path, document.path) == 0)
			case .undoing:
				let stage = directory.appendingPathComponent(try #require(try Self.savesOwnEntries(in: directory).first))
				let doc = stage.appendingPathComponent("doc")
				try #require(rename(doc.path, racerAside.path) == 0)
				try #require(rename(document.path, doc.path) == 0)
			default:
				break
			}
		}

		var thrown: (any Error)?
		do {
			try buffer.save()
		} catch {
			thrown = error
		}
		guard case let .fileChangedOnDiskKeptAside(path, keptAt) = thrown as? DocumentIOError else {
			Issue.record("expected fileChangedOnDiskKeptAside, got \(String(describing: thrown))")
			return
		}
		#expect(path == document.path)
		#expect(try Self.read(URL(fileURLWithPath: keptAt)) == "mine\n")
		#expect(try Self.read(racerAside) == "theirs\n")
		#expect(buffer.isDirty)
	}

	// MARK: - Seams for protections a save alone cannot reach

	/// K7 step 2: the folder is opened with `O_NOFOLLOW_ANY` after the path was resolved, so a link
	/// put at the folder, or at any folder above it, between resolution and the open fails the open
	/// instead of being followed into another folder. Only an `.unknown` binding shows this alone: a
	/// bound save is also refused by the folder's identity (K7.1, F1).
	@Test(arguments: [false, true])
	func aLinkPutInTheResolvedPathBeforeTheFolderIsOpenedIsNotFollowed(atAncestor: Bool) throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let above = directory.appendingPathComponent("A", isDirectory: true)
		let folder = above.appendingPathComponent("D", isDirectory: true)
		let victimAbove = directory.appendingPathComponent("V", isDirectory: true)
		let victimFolder = victimAbove.appendingPathComponent("D", isDirectory: true)
		try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
		try FileManager.default.createDirectory(at: victimFolder, withIntermediateDirectories: true)
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: folder)
		let victim = try TestSupport.write("victim\n", to: "doc.txt", in: victimFolder)
		let (swapped, target) = atAncestor ? (above, victimAbove) : (folder, victimFolder)
		let aside = swapped.deletingLastPathComponent()
			.appendingPathComponent(swapped.lastPathComponent + ".aside", isDirectory: true)

		var linked = false
		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try DocumentIO.writeAtomically(Data("mine\n".utf8), to: document, binding: .unknown) { step in
				guard step == .folderResolved, !linked else { return }
				linked = true
				try #require(rename(swapped.path, aside.path) == 0)
				try FileManager.default.createSymbolicLink(at: swapped, withDestinationURL: target)
			}
		}
		#expect(linked)
		#expect(try Self.read(victim) == "victim\n")
		#expect(try Self.savesOwnEntries(in: victimFolder).isEmpty)
		let moved = atAncestor ? aside.appendingPathComponent("D/doc.txt") : aside.appendingPathComponent("doc.txt")
		#expect(try Self.read(moved) == "opened\n")
	}

	/// K7 step 3: the opened staging directory must be this user's. A test runs as one user and
	/// cannot give a directory away (chown is EPERM), so the owner the check expects is injected
	/// instead: the real `fstat` owner then differs from it, as it would for a directory another
	/// user put at the staging name. The save refuses before anything is staged.
	@Test func aStagingDirectoryOwnedBySomeoneElseIsRefused() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let someoneElse: uid_t = geteuid() == 0 ? 1 : 0

		var thrown: (any Error)?
		do {
			try DocumentIO.writeAtomically(
				Data("mine\n".utf8), to: document, binding: .unknown, stagingOwner: someoneElse)
		} catch {
			thrown = error
		}
		#expect(try Self.read(document) == "opened\n")
		guard case let .writeFailed(_, reason) = thrown as? DocumentIOError else {
			Issue.record("expected writeFailed, got \(String(describing: thrown))")
			return
		}
		#expect(reason == "the staging directory was replaced")
	}

	/// K7.2, N4, read from the volume's flags: a volume whose `statfs` flags carry
	/// `MNT_IGNORE_OWNERSHIP` saves through the checked rename, so a file swapped in before it is
	/// refused by the check and never swapped out and back. Without the flag the same race takes the
	/// swap and its undo. The flags are supplied, as `freeSpace` supplies the capacity, because no
	/// test can mount such a volume.
	@Test(arguments: [true, false])
	func theVolumeFlagsDecideWhetherTheSaveSwaps(ignoresOwnership: Bool) throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("opened\n", to: "doc.txt", in: directory)
		let loaded = try DocumentIO.load(url: document)
		let flags = ignoresOwnership ? UInt32(MNT_IGNORE_OWNERSHIP) : 0

		var undone = false
		#expect(throws: DocumentIOError.fileChangedOnDisk(path: document.path)) {
			try DocumentIO.writeAtomically(
				Data("mine\n".utf8), to: document, binding: loaded.binding, volumeFlags: flags
			) { step in
				switch step {
				case .swap:
					let racer = try TestSupport.write("theirs\n", to: "racer.new", in: directory)
					try #require(rename(racer.path, document.path) == 0)
				case .undoing:
					undone = true
				default:
					break
				}
			}
		}
		#expect(undone == !ignoresOwnership)
		#expect(try Self.read(document) == "theirs\n")
	}

	// MARK: - Hardening K7, item 3: the staged bytes are fsynced

	/// K7-3g: the staged file is fsynced before it is published. A test cannot see durability, but it
	/// can see that the sync is made and its failure counted: an `fsync` that fails (a `POSIXError` at
	/// `.syncing` stands in for its errno) refuses the save, leaves the original as it was and removes
	/// the staging directory. Without the sync the save would report success.
	@Test func aSyncThatFailsRefusesTheSaveAndKeepsTheOriginal() throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let document = try TestSupport.write("old\n", to: "doc.txt", in: directory)

		#expect(throws: DocumentIOError.writeFailed(path: document.path, reason: String(cString: strerror(EIO)))) {
			try DocumentIO.save(
				documentBytes: Data("new\n".utf8), uniMode: .utf8NoBOM, codePage: -1, to: document,
				step: { if $0 == .syncing { throw POSIXError(.EIO) } })
		}
		#expect(try Self.read(document) == "old\n")
		let entries = try FileManager.default.contentsOfDirectory(atPath: directory.path)
		#expect(entries == ["doc.txt"])
	}
}
