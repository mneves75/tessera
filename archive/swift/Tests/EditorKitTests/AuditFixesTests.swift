import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// The EditorKit fixes found by the 2026-11-10 audit (docs/specs/fixes/spec.md, X1-X5). Each test was
/// seen failing on the code before its fix, except X4's, which pins the behaviour the deleted dead
/// assignment already had and is marked so. X6 has no test here: no test could be made to fail.
@MainActor
struct AuditFixesTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - X1

	/// `Editor.attach` refuses a released document and keeps the old one (Editor.swift:210-214); the
	/// store must then keep the scratch view's owner, so a later read on the released buffer does not
	/// read another buffer's document through it.
	@Test func x1AFailedScratchAttachKeepsThePreviousOwner() throws {
		let workspace = try TestSupport.workspace()
		let store = workspace.store
		let previous = try store.newUntitledBuffer()
		let released = try store.newUntitledBuffer()
		try store.editor(for: previous).setText(Data("previous\n".utf8))
		try #require(store.scratch.documentOwner === previous)

		store.scratch.release(released.document)
		_ = store.editor(for: released)

		#expect(store.scratch.documentOwner === previous)
		#expect(store.scratch.text == Data("previous\n".utf8))
		// The store still knows the scratch view shows `previous`: asking for it again needs no attach,
		// and asking for the released buffer again tries the attach again instead of trusting a record.
		#expect(store.editor(for: previous).text == Data("previous\n".utf8))
		#expect(store.scratch.documentOwner === previous)
	}

	// MARK: - Sessions

	private struct SessionFixture {
		let root: URL
		let directory: SettingsDirectory
		let controller: SessionController
	}

	private func sessionFixture() throws -> SessionFixture {
		let root = try TestSupport.temporaryDirectory()
		let directory = SettingsDirectory(url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		let controller = SessionController(directory: directory)
		try controller.prepareDirectories()
		return SessionFixture(root: root, directory: directory, controller: controller)
	}

	// MARK: - X2

	/// `userReadOnly` is the user's flag alone (Parameters.cpp:4874; Buffer.h keeps `_isUserReadOnly`
	/// apart from `_isFileReadOnly`): a file that is read-only on disk is not stored as user read-only,
	/// and once it is writable it restores writable.
	@Test func x2AFileReadOnlyOnDiskIsNotSavedAsUserReadOnly() async throws {
		let fixture = try sessionFixture()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o644], ofItemAtPath: fixture.root.appendingPathComponent("locked.txt").path)
			try? FileManager.default.removeItem(at: fixture.root)
		}
		fixture.controller.settings.enablesSessionSnapshot = false
		let url = try TestSupport.write("locked\n", to: "locked.txt", in: fixture.root)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)

		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: url))
		try #require(buffer.isReadOnly)
		let session = try fixture.controller.writeSession(of: workspace)
		let entry = try #require(session.mainViewFiles.first { $0.fileName == url.path })
		#expect(!entry.isUserReadOnly)

		try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
		let relaunched = SessionController(directory: fixture.directory)
		try relaunched.prepareDirectories()
		let restoredWorkspace = try TestSupport.workspace()
		try #require(await relaunched.restore(into: restoredWorkspace) != nil)
		let restored = try #require(restoredWorkspace.activeBuffer)
		#expect(restored.fileURL == url)
		#expect(!restored.isReadOnly)
	}

	/// The user's flag a session stores is restored on a writable file, makes the document read-only,
	/// and is written back. This pins behaviour the fix keeps; it passed before the fix too.
	@Test func x2TheUserFlagRoundTrips() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		fixture.controller.settings.enablesSessionSnapshot = false
		let url = try TestSupport.write("text\n", to: "notes.txt", in: fixture.root)
		let workspace = try TestSupport.workspace()
		_ = try #require(await workspace.open(url: url))
		let session = fixture.controller.captureSession(of: workspace)
		let entry = try #require(session.mainViewFiles.first { $0.fileName == url.path })
		entry.isUserReadOnly = true
		try fixture.controller.session.write(session)

		let relaunched = SessionController(directory: fixture.directory)
		try relaunched.prepareDirectories()
		let restoredWorkspace = try TestSupport.workspace()
		try #require(await relaunched.restore(into: restoredWorkspace) != nil)
		let restored = try #require(restoredWorkspace.activeBuffer)
		#expect(restored.isUserReadOnly)
		#expect(!restored.isFileReadOnly)
		#expect(restored.isReadOnly)
		let rewritten = relaunched.captureSession(of: restoredWorkspace)
		#expect(rewritten.mainViewFiles.first { $0.fileName == url.path }?.isUserReadOnly == true)
	}
}

extension AuditFixesTests {
	// MARK: - X3

	private struct DiskFull: Error {}

	/// A payload that cannot be written reaches the error handler, as a failed session write does,
	/// instead of vanishing in the tab-switch hook; the buffer stays changed since its last snapshot,
	/// so the next moment writes it.
	@Test func x3AFailedPayloadWriteIsReportedAndRetried() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = fixture.controller
		let workspace = try TestSupport.workspace()
		workspace.sessionHooks = controller.hooks(of: workspace)
		var errors: [Error] = []
		controller.reportError = { errors.append($0) }
		let writer = controller.snapshots.writeBytes
		controller.snapshots.writeBytes = { _, _ in throw DiskFull() }

		let first = try #require(
			await workspace.open(url: try TestSupport.write("one\n", to: "first.txt", in: fixture.root)))
		let second = try #require(
			await workspace.open(url: try TestSupport.write("two\n", to: "second.txt", in: fixture.root)))
		try second.editor.setText(Data("two edited\n".utf8))
		try #require(second.hasChangedSinceSnapshot)

		await workspace.activate(first.id, in: .main)
		#expect(errors.count == 1)
		#expect(second.hasChangedSinceSnapshot)
		#expect(second.backupFilePath == nil)

		controller.snapshots.writeBytes = writer
		await workspace.activate(second.id, in: .main)
		await workspace.activate(first.id, in: .main)
		#expect(errors.count == 1)
		#expect(!second.hasChangedSinceSnapshot)
		let payload = try #require(second.backupFilePath)
		#expect(try Data(contentsOf: URL(fileURLWithPath: payload)) == Data("two edited\n".utf8))
	}
}

extension AuditFixesTests {
	// MARK: - X4

	/// A date that is not a finite number is refused as `.notFinite` (code 7), not as out of range.
	/// It passed before the dead first assignment was deleted too: it pins the behaviour.
	@Test func x4ANonFiniteDateIsRefusedAsNotFinite() {
		for interval in [Double.infinity, -Double.infinity, Double.nan] {
			#expect(throws: FileTimeError.notFinite) {
				_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: interval))
			}
		}
	}
}

extension AuditFixesTests {
	// MARK: - X5

	/// The New Document default is this system's line ending (`EolType::osdefault`, Parameters.h:498),
	/// which on macOS is LF (ENC-EOL-1): a new document is Unix and Enter inserts "\n".
	@Test func x5ANewDocumentUsesLF() async throws {
		let workspace = try TestSupport.workspace()
		let buffer = try await workspace.newDocument()
		#expect(buffer.eol == .unix)
		let editor = workspace.pane(.main).editor
		try editor.setText(Data("a".utf8))
		editor.send(Sci.SCI_DOCUMENTEND)
		editor.send(Sci.SCI_NEWLINE)
		#expect(buffer.text == Data("a\n".utf8))
	}

	/// A loaded file with no line break at all takes the New Document default (ENC-EOL-1).
	@Test func x5AFileWithoutALineBreakLoadsAsUnix() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(
			await workspace.open(url: try TestSupport.write("one line", to: "one.txt", in: directory)))
		#expect(buffer.eol == .unix)
	}
}

extension AuditFixesTests {
	// MARK: - X2, the two flags together

	/// A file that is still read-only on disk restores read-only when the session's user flag is off:
	/// restore applies the user flag only, and the file's own flag still applies (`Buffer::isReadOnly`,
	/// Buffer.h:238). The code before X2 set the document from the session's flag alone.
	@Test func x2AFileStillReadOnlyOnDiskRestoresReadOnly() async throws {
		let fixture = try sessionFixture()
		let url = fixture.root.appendingPathComponent("locked.txt")
		defer {
			try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
			try? FileManager.default.removeItem(at: fixture.root)
		}
		fixture.controller.settings.enablesSessionSnapshot = false
		try TestSupport.write("locked\n", to: "locked.txt", in: fixture.root)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
		let workspace = try TestSupport.workspace()
		_ = try #require(await workspace.open(url: url))
		try fixture.controller.writeSession(of: workspace)

		let relaunched = SessionController(directory: fixture.directory)
		try relaunched.prepareDirectories()
		let restoredWorkspace = try TestSupport.workspace()
		try #require(await relaunched.restore(into: restoredWorkspace) != nil)
		let restored = try #require(restoredWorkspace.activeBuffer)
		#expect(!restored.isUserReadOnly)
		#expect(restored.isFileReadOnly)
		#expect(restored.isReadOnly)
	}

	/// The user flag survives a change of the file's own flag: SCI_SETREADONLY is set from both
	/// (ScintillaEditView.cpp:2478 sends `Buffer::isReadOnly()`), so a file that becomes writable again
	/// leaves a user-read-only buffer read-only.
	@Test func x2TheUserFlagSurvivesAChangeOfTheFilesFlag() async throws {
		let directory = try TestSupport.temporaryDirectory()
		let url = directory.appendingPathComponent("notes.txt")
		defer {
			try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
			try? FileManager.default.removeItem(at: directory)
		}
		try TestSupport.write("text\n", to: "notes.txt", in: directory)
		let workspace = try TestSupport.workspace()
		let buffer = try #require(await workspace.open(url: url))
		buffer.setUserReadOnly(true)

		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
		await workspace.checkExternalChanges()
		try #require(buffer.isFileReadOnly)
		try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
		await workspace.checkExternalChanges()
		#expect(!buffer.isFileReadOnly)
		#expect(buffer.isReadOnly)

		buffer.setUserReadOnly(false)
		#expect(!buffer.isReadOnly)
	}
}

extension AuditFixesTests {
	// MARK: - X6

	private struct SyncFailed: Error {}

	private func mode(of path: String) throws -> Int {
		let attributes = try FileManager.default.attributesOfItem(atPath: path)
		return (attributes[.posixPermissions] as? NSNumber)?.intValue ?? -1
	}

	/// The payload's temporary file is synced before it is moved into place. This pins that the sync
	/// step runs once, on the temporary file, before the move; it cannot show that the kernel flushed.
	@Test func x6ThePayloadIsSyncedOnceOnTheTemporaryFileBeforeTheMove() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = fixture.controller
		let workspace = try TestSupport.workspace()
		let buffer = try #require(
			await workspace.open(url: try TestSupport.write("one\n", to: "a.txt", in: fixture.root)))
		try buffer.editor.setText(Data("edited\n".utf8))

		var synced: [(file: URL, bytes: Data?, payloadNames: [String])] = []
		controller.snapshots.syncFile = { file in
			let backup = fixture.directory.backupDirectory.path
			synced.append(
				(file, try? Data(contentsOf: file),
				 (try? FileManager.default.contentsOfDirectory(atPath: backup)) ?? []))
			try SnapshotStore.fsyncFile(file)
		}
		_ = try controller.snapshot(buffer, of: workspace)

		let payload = try #require(buffer.backupFilePath)
		try #require(synced.count == 1)
		let sync = synced[0]
		#expect(sync.file.path != payload)
		#expect(sync.file.deletingLastPathComponent().path == (payload as NSString).deletingLastPathComponent)
		#expect(sync.bytes == Data("edited\n".utf8))
		// At the sync, the payload's final path held only its empty reservation, not the new bytes.
		#expect(sync.payloadNames.contains((payload as NSString).lastPathComponent))
		#expect(try Data(contentsOf: URL(fileURLWithPath: payload)) == Data("edited\n".utf8))
		#expect(!FileManager.default.fileExists(atPath: sync.file.path))
	}

	/// A sync that fails fails the write: no payload and no temporary file are left, and the failure
	/// reaches the error handler (X3's path).
	@Test func x6ASyncFailureFailsTheWriteAndLeavesNothing() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = fixture.controller
		var errors: [Error] = []
		controller.reportError = { errors.append($0) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(
			await workspace.open(url: try TestSupport.write("one\n", to: "a.txt", in: fixture.root)))
		try buffer.editor.setText(Data("edited\n".utf8))
		var calls = 0
		controller.snapshots.syncFile = { _ in
			calls += 1
			throw SyncFailed()
		}

		#expect(throws: (any Error).self) { _ = try controller.snapshot(buffer, of: workspace) }
		#expect(calls == 1)
		#expect(errors.count == 1)
		#expect(buffer.backupFilePath == nil)
		#expect(buffer.hasChangedSinceSnapshot)
		let left = try FileManager.default.contentsOfDirectory(atPath: fixture.directory.backupDirectory.path)
		#expect(left.isEmpty)
	}

	/// Pins what the writer already did before X6 and must keep: a payload is 0600 after a write and a
	/// rewrite, and no temporary file is left beside it.
	@Test func x6APayloadStaysPrivateAcrossARewrite() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = fixture.controller
		let workspace = try TestSupport.workspace()
		let buffer = try #require(
			await workspace.open(url: try TestSupport.write("one\n", to: "a.txt", in: fixture.root)))

		try buffer.editor.setText(Data("first\n".utf8))
		_ = try controller.snapshot(buffer, of: workspace)
		let payload = try #require(buffer.backupFilePath)
		#expect(try mode(of: payload) == 0o600)
		try buffer.editor.setText(Data("second\n".utf8))
		_ = try controller.snapshot(buffer, of: workspace)
		#expect(buffer.backupFilePath == payload)
		#expect(try Data(contentsOf: URL(fileURLWithPath: payload)) == Data("second\n".utf8))
		#expect(try mode(of: payload) == 0o600)
		let names = try FileManager.default.contentsOfDirectory(atPath: fixture.directory.backupDirectory.path)
		#expect(names == [(payload as NSString).lastPathComponent])
	}

	/// Pins what the writer already did before X6 and must keep: a symbolic link planted at the payload
	/// name is refused, and the file it points to is untouched.
	@Test func x6ALinkPlantedAtThePayloadNameIsRefused() async throws {
		let fixture = try sessionFixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let controller = fixture.controller
		var errors: [Error] = []
		controller.reportError = { errors.append($0) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(
			await workspace.open(url: try TestSupport.write("one\n", to: "a.txt", in: fixture.root)))
		try buffer.editor.setText(Data("first\n".utf8))
		_ = try controller.snapshot(buffer, of: workspace)
		let payload = try #require(buffer.backupFilePath)

		let victim = try TestSupport.write("victim\n", to: "victim.txt", in: fixture.root)
		try FileManager.default.removeItem(atPath: payload)
		try FileManager.default.createSymbolicLink(atPath: payload, withDestinationPath: victim.path)
		try buffer.editor.setText(Data("second\n".utf8))

		#expect(throws: (any Error).self) { _ = try controller.snapshot(buffer, of: workspace) }
		#expect(errors.count == 1)
		#expect(try Data(contentsOf: victim) == Data("victim\n".utf8))
		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: payload) == victim.path)
	}
}
