import AppKit
import Foundation
import NppCore

/// Where Tessera keeps the files Notepad++ keeps in its user folder: `session.xml`, its corruption
/// backup, the snapshot payloads, and the launch marker (docs/spec/02-formats/session.md).
///
/// The production value is `~/Library/Application Support/Tessera/`. Every test builds one over a
/// temporary folder; nothing here touches the real one unless the app asks for it.
public struct SettingsDirectory: Sendable, Equatable {
	public let url: URL

	public init(url: URL) {
		self.url = url
	}

	public static var applicationSupport: SettingsDirectory {
		let manager = FileManager.default
		let base =
			manager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
			?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(
				"Library/Application Support", isDirectory: true)
		return SettingsDirectory(url: base.appendingPathComponent("Tessera", isDirectory: true))
	}

	public var sessionFile: URL { url.appendingPathComponent("session.xml") }
	/// `SESSION_BACKUP_EXT` (Parameters.cpp:654).
	public var sessionBackupFile: URL {
		url.appendingPathComponent("session.xml.inCaseOfCorruption.bak")
	}
	public var sessionFailedFile: URL { url.appendingPathComponent("session.xml.fail2Load") }
	public var backupDirectory: URL { url.appendingPathComponent("backup", isDirectory: true) }
	/// MAC-LAUNCH-1's marker: present while a launch is in progress.
	public var launchingMarker: URL { url.appendingPathComponent("launching") }

	/// Creates the settings folder and its `backup/` folder, on demand. `backup/` holds document text,
	/// so it is made exactly 0700 whatever the umask, and whatever mode an earlier run left it with
	/// (SEC-16, MAC-REST-1 in 12-macos-integration.md).
	public func createIfNeeded() throws {
		try FileManager.default.createDirectory(
			at: backupDirectory, withIntermediateDirectories: true)
		try FileManager.default.setAttributes(
			[.posixPermissions: 0o700], ofItemAtPath: backupDirectory.path)
	}
}

/// Notepad++'s three session settings, with its defaults (Parameters.h:870-873).
///
/// Nothing persists them yet: they are read from and written to `config.xml` in M7, so there is no
/// `UserDefaults` key and no interim store. Tests inject other values through this type.
public struct SessionSettings: Sendable, Equatable {
	/// *Remember current session for next launch* (`_rememberLastSession`), on by default.
	public var remembersCurrentSession = true
	/// *Enable session snapshot and periodic backup* (`_isSnapshotMode`), on by default.
	public var enablesSessionSnapshot = true
	/// `_snapshotBackupTiming`, 7000 ms.
	public var snapshotBackupTimingMilliseconds = 7000
	/// This run only: `-nosession` on the command line (`_isCmdlineNosessionActivated`), or
	/// MAC-LAUNCH-1's "Don't Reopen Documents", which makes the whole run behave as `-nosession`.
	public var disablesSessionForThisRun = false

	/// The timer cannot ask more often than once a second (`Parameters.h:873`'s minimum).
	public static let minimumSnapshotBackupTimingMilliseconds = 1000

	public init() {}

	/// `NppGUI::isSnapshotMode()` (Parameters.h:871): both settings on and no `-nosession`.
	public var isSnapshotMode: Bool {
		enablesSessionSnapshot && remembersCurrentSession && !disablesSessionForThisRun
	}

	/// VIEW-QUIT-1 step 4: the session file is written with *Remember current session* on and no
	/// `-nosession`.
	public var writesSession: Bool {
		remembersCurrentSession && !disablesSessionForThisRun
	}

	/// The timer's period, with upstream's floor.
	public var snapshotInterval: Duration {
		.milliseconds(max(snapshotBackupTimingMilliseconds, Self.minimumSnapshotBackupTimingMilliseconds))
	}
}

/// Failures of the session file's own procedure, distinct from the parse failures the façade reports.
public enum SessionStoreError: Error, Equatable, LocalizedError {
	case backupFailed(String)
	case writeFailed(String)
	case verifyFailed(String)
	case restoreFailed(String)

	public var errorDescription: String? {
		switch self {
		case let .backupFailed(reason):
			"The previous session could not be backed up: \(reason)"
		case let .writeFailed(reason):
			"The session could not be written: \(reason)"
		case let .verifyFailed(reason):
			"The session that was written could not be read back: \(reason)"
		case let .restoreFailed(reason):
			"The session backup could not be restored: \(reason)"
		}
	}
}

/// The file-level steps of SES-WRITE-1 and SES-READ-1. The default is the real file system and
/// NppCore's reader and writer; a test injects a failing write to reach the recovery path.
public struct SessionFileOperations: Sendable {
	public var write: @Sendable (NPCSessionData, URL) throws -> Void
	public var read: @Sendable (URL, URL) throws -> NPCSessionData
	public var copy: @Sendable (URL, URL) throws -> Void
	public var move: @Sendable (URL, URL) throws -> Void
	public var remove: @Sendable (URL) throws -> Void
	public var fileExists: @Sendable (URL) -> Bool

	public init(
		write: @escaping @Sendable (NPCSessionData, URL) throws -> Void,
		read: @escaping @Sendable (URL, URL) throws -> NPCSessionData,
		copy: @escaping @Sendable (URL, URL) throws -> Void,
		move: @escaping @Sendable (URL, URL) throws -> Void,
		remove: @escaping @Sendable (URL) throws -> Void,
		fileExists: @escaping @Sendable (URL) -> Bool
	) {
		self.write = write
		self.read = read
		self.copy = copy
		self.move = move
		self.remove = remove
		self.fileExists = fileExists
	}

	public static let system = SessionFileOperations(
		write: { session, url in try NPCSession.write(session, toPath: url.path) },
		read: { url, backupDirectory in
			try NPCSession.readSession(
				atPath: url.path, backupDirectory: backupDirectory.path, allowsNetworkPaths: nil)
		},
		copy: { source, target in
			if FileManager.default.fileExists(atPath: target.path) {
				try FileManager.default.removeItem(at: target)
			}
			try FileManager.default.copyItem(at: source, to: target)
		},
		move: { source, target in
			if FileManager.default.fileExists(atPath: target.path) {
				try FileManager.default.removeItem(at: target)
			}
			try FileManager.default.moveItem(at: source, to: target)
		},
		remove: { try FileManager.default.removeItem(at: $0) },
		fileExists: { FileManager.default.fileExists(atPath: $0.path) })
}

/// `session.xml` itself: SES-WRITE-1's backup, write, verification and restore, and SES-READ-1's
/// fall back to the corruption backup.
@MainActor
public final class SessionStore {
	public let directory: SettingsDirectory
	public var operations: SessionFileOperations

	public init(directory: SettingsDirectory, operations: SessionFileOperations = .system) {
		self.directory = directory
		self.operations = operations
	}

	/// Moves the unreadable or failed `session.xml` to `session.xml.fail2Load`, replacing an older one.
	private func quarantineFailedFile() throws {
		guard operations.fileExists(directory.sessionFile) else { return }
		if operations.fileExists(directory.sessionFailedFile) {
			try operations.remove(directory.sessionFailedFile)
		}
		try operations.move(directory.sessionFile, directory.sessionFailedFile)
	}

	/// The session on disk, or nil when there is none.
	///
	/// SES-READ-1: a file that fails to parse falls back to `session.xml.inCaseOfCorruption.bak`.
	/// Safety adaptation (authorized, docs/spec/02-formats/session.md SES-WRITE-1 step 4): an
	/// interrupted recovery quarantines the failed file first and can leave the backup as the only
	/// readable copy, so a missing primary is also answered from the backup — but only when the backup
	/// really parses. The backup is read, never rewritten here, so the last readable bytes survive.
	public func read() throws -> NPCSessionData? {
		if operations.fileExists(directory.sessionFile) {
			do {
				return try operations.read(directory.sessionFile, directory.backupDirectory)
			} catch {
				guard operations.fileExists(directory.sessionBackupFile) else { throw error }
				return try operations.read(directory.sessionBackupFile, directory.backupDirectory)
			}
		}
		guard operations.fileExists(directory.sessionBackupFile) else { return nil }
		return try operations.read(directory.sessionBackupFile, directory.backupDirectory)
	}

	/// SES-WRITE-1, in upstream's order (`NppParameters::writeSession`, Parameters.cpp:4833-4997).
	///
	/// One addition over upstream, for data safety: a `session.xml` that no longer parses is never
	/// copied over the corruption backup. It is quarantined as `session.xml.fail2Load` and the last
	/// known-good backup is put back in its place first, so the backup keeps holding a readable
	/// session and the write preserves the unknown XML of the file that was actually recovered.
	public func write(_ session: NPCSessionData) throws {
		try directory.createIfNeeded()

		// 1. Back up the session file that is about to be overwritten.
		var hasBackup = false
		if operations.fileExists(directory.sessionFile) {
			let primaryParses =
				(try? operations.read(directory.sessionFile, directory.backupDirectory)) != nil
			if primaryParses {
				do {
					try operations.copy(directory.sessionFile, directory.sessionBackupFile)
					hasBackup = true
				} catch {
					// Upstream warns and carries on: a lost backup must not stop the write.
					hasBackup = false
				}
			} else if operations.fileExists(directory.sessionBackupFile) {
				// The primary is corrupt and a good backup exists: quarantine the primary and make
				// the backup the file the write starts from. The backup itself is left in place.
				do {
					try quarantineFailedFile()
					try operations.copy(directory.sessionBackupFile, directory.sessionFile)
					hasBackup = true
				} catch {
					throw SessionStoreError.restoreFailed(error.localizedDescription)
				}
			}
		} else if operations.fileExists(directory.sessionBackupFile),
			(try? operations.read(directory.sessionBackupFile, directory.backupDirectory)) != nil
		{
			// An earlier recovery stopped after the quarantine, so only the backup is left. Put it
			// back before writing: the write's unknown-XML template must be the recovered session,
			// not an empty file, and a later failure must be able to restore it.
			do {
				try operations.copy(directory.sessionBackupFile, directory.sessionFile)
				hasBackup = true
			} catch {
				throw SessionStoreError.restoreFailed(error.localizedDescription)
			}
		}

		// 2 and 3. Write, then read it back and parse it ("double checking").
		do {
			try operations.write(session, directory.sessionFile)
			_ = try operations.read(directory.sessionFile, directory.backupDirectory)
		} catch {
			// 4. The failed file goes aside and the backup comes back. The backup is copied, not
			// consumed, so the last known-good session survives the recovery too.
			guard hasBackup else { throw error }
			do {
				try quarantineFailedFile()
				try operations.copy(directory.sessionBackupFile, directory.sessionFile)
			} catch let recoveryFailure {
				throw SessionStoreError.restoreFailed(
					"\(error.localizedDescription); \(recoveryFailure.localizedDescription)")
			}
			throw error
		}
	}
}

/// The snapshot payloads in `<settings>/backup/`: VIEW-SNAP-1's write, reuse and delete, and the
/// payload bytes `FileManager::backupCurrentBuffer` writes (Buffer.cpp:1287-1434).
@MainActor
public final class SnapshotStore {
	/// What one snapshot moment did.
	public struct Result: Equatable, Sendable {
		/// The payload that was written, nil when nothing was written.
		public var url: URL?
		/// The payload that was deleted, nil when nothing was deleted.
		public var deletedPayload: String?
		/// Whether a payload path appeared or disappeared, which rewrites `session.xml`
		/// (Buffer.cpp:1428-1432).
		public var changedSession: Bool

		public init(url: URL? = nil, deletedPayload: String? = nil, changedSession: Bool = false) {
			self.url = url
			self.deletedPayload = deletedPayload
			self.changedSession = changedSession
		}

		public static let nothing = Result()
	}

	public let directory: SettingsDirectory
	/// The clock behind the payload's name; a test fixes it.
	public var now: () -> Date = Date.init
	public var timeZone: TimeZone = .current
	/// The bytes land atomically and durably (`Buffer.cpp:1389-1400`, and this repository's rule for
	/// every write). Set in `init` to `writeAtomically` with this store's `syncFile`.
	public var writeBytes: @MainActor (Data, URL) throws -> Void = { _, _ in }
	/// Flushes a written file to disk before it is moved into place (X6). A test replaces it to see
	/// that it runs, and when.
	public var syncFile: @MainActor (URL) throws -> Void = SnapshotStore.fsyncFile
	public var fileExists: @MainActor (URL) -> Bool = { FileManager.default.fileExists(atPath: $0.path) }
	public var removeFile: @MainActor (URL) throws -> Void = {
		try FileManager.default.removeItem(at: $0)
	}

	public init(directory: SettingsDirectory) {
		self.directory = directory
		writeBytes = { [unowned self] data, url in
			// A `backup/` removed while a buffer keeps its payload path comes back, 0700.
			try self.directory.createIfNeeded()
			try SnapshotStore.writeAtomically(data, to: url, sync: self.syncFile)
		}
	}

	/// `<file name>@YYYY-MM-DD_HHMMSS` in local time (`Buffer.cpp:1330-1336`).
	public func payloadName(forFileName fileName: String, at date: Date, timeZone: TimeZone? = nil) -> String {
		let formatter = DateFormatter()
		formatter.locale = Locale(identifier: "en_US_POSIX")
		formatter.timeZone = timeZone ?? self.timeZone
		formatter.dateFormat = "yyyy-MM-dd_HHmmss"
		return "\(fileName)@\(formatter.string(from: date))"
	}

	/// `<settings>/backup/<name>@<time>` (02-formats/session.md, "Location").
	public func payloadURL(forFileName fileName: String, at date: Date, timeZone: TimeZone? = nil) -> URL {
		directory.backupDirectory.appendingPathComponent(
			payloadName(forFileName: fileName, at: date, timeZone: timeZone))
	}

	/// The payload path this buffer owns: the one it already has, or a newly reserved one.
	///
	/// SES-EX-1: the plain name when it is free, then the first unused `-2`, `-3`… suffix after the
	/// timestamp. A path is reserved by creating it exclusively, so two buffers that choose the same
	/// second never share — and never replace — one payload.
	public func reservePayloadURL(for buffer: Buffer, at date: Date) throws -> URL {
		if let path = buffer.backupFilePath {
			return URL(fileURLWithPath: path)
		}
		let base = payloadName(forFileName: buffer.name, at: date)
		for suffix in 1...999 {
			let name = suffix == 1 ? base : "\(base)-\(suffix)"
			let url = directory.backupDirectory.appendingPathComponent(name)
			if reserveExclusively(url) {
				return url
			}
		}
		throw SessionStoreError.writeFailed("No free snapshot name for “\(buffer.name)”.")
	}

	/// Creates `url` if and only if nothing is there, never following a link at that path, exactly
	/// 0600 whatever the umask.
	private func reserveExclusively(_ url: URL) -> Bool {
		try? directory.createIfNeeded()
		let descriptor = open(url.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
		guard descriptor >= 0 else { return false }
		defer { close(descriptor) }
		guard fchmod(descriptor, 0o600) == 0 else {
			Darwin.unlink(url.path)
			return false
		}
		return true
	}

	/// VIEW-SNAP-1 for one buffer.
	///
	/// Dirty and changed since the last snapshot: write the payload (reusing the buffer's own path)
	/// and clear the flag. Dirty and unchanged: nothing. Clean with a payload: delete it. A large
	/// file is never snapshotted (Buffer.cpp:1292-1294).
	public func snapshot(_ buffer: Buffer) throws -> Result {
		guard !buffer.isLargeFile else { return .nothing }

		if buffer.isDirty {
			guard buffer.hasChangedSinceSnapshot else { return .nothing }
			let hadPath = buffer.backupFilePath != nil
			let url = try reservePayloadURL(for: buffer, at: now())
			let bytes = try buffer.snapshotPayloadBytes()
			do {
				try writeBytes(bytes, url)
			} catch {
				// A reservation that could not be filled is ours to remove; the next moment reserves
				// a fresh name instead of leaving an empty payload behind.
				if !hadPath {
					try? removeFile(url)
				}
				throw SessionStoreError.writeFailed(error.localizedDescription)
			}
			let isNewPath = !hadPath
			buffer.setBackupFilePath(url.path)
			buffer.markSnapshotWritten()
			return Result(url: url, changedSession: isNewPath)
		}

		// Clean: the payload has nothing to offer any more.
		guard let path = buffer.backupFilePath else { return .nothing }
		buffer.setBackupFilePath(nil)
		try? removeFile(URL(fileURLWithPath: path))
		return Result(deletedPayload: path, changedSession: true)
	}

	public func deletePayload(at path: String) throws {
		try? removeFile(URL(fileURLWithPath: path))
	}

	/// Writes beside the target, syncs, and renames, so a payload is never half written and survives a
	/// power loss once it is in place.
	///
	/// The temporary name is random and is never reused, and the temporary file is created exclusively
	/// without following a link, so a file planted at a predictable name can neither be followed nor
	/// truncated. It holds document text, so it is exactly 0600 whatever the umask (SEC-16). The
	/// target may already exist: SES-EX-1 reserves the path first (mode 0600), and the bytes then
	/// replace the reservation, keeping its mode. A symbolic link at the target is not followed: the
	/// replacement refuses it. The temporary file is synced with `sync` before the move, as
	/// DocumentIO's writer syncs before its rename; any failure removes it.
	@MainActor
	public static func writeAtomically(
		_ data: Data, to url: URL, sync: @MainActor (URL) throws -> Void = SnapshotStore.fsyncFile
	) throws {
		let temporary = url.deletingLastPathComponent().appendingPathComponent(
			"\(url.lastPathComponent).tmp.\(UUID().uuidString)")
		let descriptor = open(
			temporary.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
		guard descriptor >= 0 else {
			throw SessionStoreError.writeFailed(String(cString: strerror(errno)))
		}
		do {
			defer { close(descriptor) }
			guard fchmod(descriptor, 0o600) == 0 else {
				throw SessionStoreError.writeFailed(String(cString: strerror(errno)))
			}
			try DocumentIO.writeAll(data, toDescriptor: descriptor, path: temporary.path)
		} catch {
			try? FileManager.default.removeItem(at: temporary)
			throw error
		}
		do {
			try sync(temporary)
			if FileManager.default.fileExists(atPath: url.path) {
				_ = try FileManager.default.replaceItemAt(url, withItemAt: temporary)
			} else {
				try FileManager.default.moveItem(at: temporary, to: url)
			}
		} catch {
			try? FileManager.default.removeItem(at: temporary)
			throw error
		}
	}

	/// `fsync` on the file at `url`, opened without following a link.
	public static func fsyncFile(_ url: URL) throws {
		let descriptor = open(url.path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
		guard descriptor >= 0 else {
			throw SessionStoreError.writeFailed(String(cString: strerror(errno)))
		}
		defer { close(descriptor) }
		guard fsync(descriptor) == 0 else {
			throw SessionStoreError.writeFailed(String(cString: strerror(errno)))
		}
	}
}

/// The session as a whole: capture, snapshot, write and restore, over one `Workspace`.
///
/// The workspace reports the moments (`Workspace.SessionHooks`); this type owns the files, so the
/// tab rules stay testable without a settings folder.
@MainActor
public final class SessionController {
	public var settings: SessionSettings
	public let directory: SettingsDirectory
	public let session: SessionStore
	public let snapshots: SnapshotStore

	/// The File Browser block of the session read at launch, carried into every write (`includeFileBrowser`,
	/// NppIO.cpp:2937): M2b has no browser panel, and dropping the block would delete a user's state.
	public var fileBrowser: NPCSessionData?

	public init(
		directory: SettingsDirectory, settings: SessionSettings = SessionSettings(),
		operations: SessionFileOperations = .system
	) {
		self.directory = directory
		self.settings = settings
		self.session = SessionStore(directory: directory, operations: operations)
		self.snapshots = SnapshotStore(directory: directory)
	}

	public func prepareDirectories() throws {
		try directory.createIfNeeded()
	}

	// MARK: - Snapshots (VIEW-SNAP-1)

	/// One snapshot moment for the active buffer of the workspace.
	@discardableResult
	public func snapshotActiveBuffer(of workspace: Workspace) throws -> SnapshotStore.Result {
		guard settings.isSnapshotMode, let buffer = workspace.activeBuffer else { return .nothing }
		return try snapshot(buffer, of: workspace)
	}

	/// A payload path that appeared or disappeared but could not be published yet. The next snapshot
	/// moment publishes it even when the buffer itself has nothing new to write, so a failed
	/// `session.xml` write can never leave a payload a crash would not find.
	private var needsSessionPersistence = false

	/// One snapshot moment for `buffer`. A new or removed payload path rewrites `session.xml` at once,
	/// so a crash after the first snapshot still finds it (Buffer.cpp:1428-1432).
	@discardableResult
	public func snapshot(_ buffer: Buffer, of workspace: Workspace) throws -> SnapshotStore.Result {
		guard settings.isSnapshotMode else { return .nothing }
		// A payload that cannot be written is reported like a session that cannot be: the hooks
		// discard the throw, and a lost crash-recovery copy must not go unnoticed. The buffer stays
		// changed since its last snapshot, so the next moment tries again.
		let result: SnapshotStore.Result
		do {
			result = try snapshots.snapshot(buffer)
		} catch {
			reportError(error)
			throw error
		}
		guard result.changedSession || needsSessionPersistence else { return result }
		guard settings.writesSession else {
			needsSessionPersistence = false
			return result
		}
		do {
			_ = try writeSession(of: workspace)
			needsSessionPersistence = false
		} catch {
			needsSessionPersistence = true
			reportError(error)
			throw error
		}
		return result
	}

	/// A tab was removed and the removal committed: publish the new membership.
	///
	/// Every committed close rewrites the session, whether the buffer was dirty, had a payload, or
	/// still has a reference in the other view — otherwise a crash after a clean close would reopen
	/// the file. Only the buffer's *last* reference deletes its snapshot payload (VIEW-CLOSE-1 step 3,
	/// NppIO.cpp:1178-1183). A failed write is reported and remembered, and the next snapshot moment
	/// publishes the new state.
	public func didClose(_ buffer: Buffer, isLastReference: Bool, of workspace: Workspace) {
		if isLastReference, settings.isSnapshotMode, let path = buffer.backupFilePath {
			buffer.setBackupFilePath(nil)
			try? snapshots.deletePayload(at: path)
		}
		guard settings.writesSession else { return }
		persistSession(of: workspace)
	}

	/// Writes the session now, remembering a failure for the next snapshot moment.
	private func persistSession(of workspace: Workspace) {
		do {
			_ = try writeSession(of: workspace)
			needsSessionPersistence = false
		} catch {
			needsSessionPersistence = true
			reportError(error)
		}
	}

	/// The moments the workspace reports.
	public func hooks(of workspace: Workspace) -> SessionHooks {
		SessionHooks(
			willDeactivate: { [weak self, weak workspace] buffer in
				guard let self, let workspace else { return }
				_ = try? self.snapshot(buffer, of: workspace)
			},
			didClose: { [weak self, weak workspace] buffer, isLastReference in
				guard let self, let workspace else { return }
				self.didClose(buffer, isLastReference: isLastReference, of: workspace)
			})
	}

	// MARK: - Capture (VIEW-QUIT-1 step 2)

	/// `Notepad_plus::getCurrentOpenedFiles` (Notepad_plus.cpp:6588-6666): both views, every buffer
	/// except an empty untitled one, with the per-view position, the bookmarks, the folds and
	/// everything else the buffer remembers.
	public func captureSession(of workspace: Workspace, browser: NPCSessionData? = nil) -> NPCSessionData {
		// `saveCurrentPos` for both views, so the position read below is the one on screen.
		for view in EditorViewID.allCases {
			if let buffer = workspace.pane(view).buffer {
				workspace.pane(view).savePosition(of: buffer)
			}
		}

		let session = NPCSessionData()
		session.activeView = workspace.activeView.rawValue
		session.activeMainIndex = workspace.main.activeIndex
		session.activeSubIndex = workspace.sub.activeIndex

		for view in EditorViewID.allCases {
			let entries = workspace.tabs(view).buffers.compactMap { id -> NPCSessionFile? in
				guard let buffer = workspace.store.buffer(id: id) else { return nil }
				// An untitled buffer with no text has nothing to remember (Notepad_plus.cpp:6607-6608).
				guard !(buffer.isUntitled && buffer.isEmpty) else { return nil }
				return entry(for: buffer, in: view, of: workspace)
			}
			if view == .main {
				session.mainViewFiles = entries
			} else {
				session.subViewFiles = entries
			}
		}

		let browserSession = browser ?? fileBrowser
		session.includeFileBrowser = true
		session.fileBrowserSelectedItem = browserSession?.fileBrowserSelectedItem ?? ""
		session.fileBrowserRoots = browserSession?.fileBrowserRoots ?? []
		return session
	}

	private func entry(for buffer: Buffer, in view: EditorViewID, of workspace: Workspace) -> NPCSessionFile {
		let entry = NPCSessionFile()
		entry.fileName = buffer.fileURL?.path ?? buffer.name
		entry.languageName =
			buffer.unreadSessionLanguage
			?? workspace.store.languageStyles.sessionName(forLanguage: buffer.languageName)
		entry.encoding = buffer.encoding.codePage
		// `userReadOnly` is written as `isUserReadOnly && !isMonitoring` (Parameters.cpp:4874): the user's
		// flag alone, never the file's own read-only attribute.
		entry.isUserReadOnly = buffer.isUserReadOnly
		entry.isMonitoring = false
		entry.isPinned = buffer.isPinned
		entry.isRTL = buffer.isRTL
		entry.isUntitledTabRenamed = buffer.isUntitledTabRenamed
		entry.individualTabColour = buffer.individualTabColour
		entry.backupFilePath = buffer.backupFilePath ?? ""
		entry.originalFileLastModifTimestampLow = UInt32(truncatingIfNeeded: buffer.sessionFileTime & 0xFFFF_FFFF)
		entry.originalFileLastModifTimestampHigh = UInt32(truncatingIfNeeded: buffer.sessionFileTime >> 32)

		let state = workspace.store.viewState(for: buffer, in: view) ?? .initial
		entry.position.startPos = Int64(min(state.caretPosition, state.anchorPosition))
		entry.position.endPos = Int64(max(state.caretPosition, state.anchorPosition))
		entry.position.selMode = Int64(state.selectionMode)
		entry.position.firstVisibleLine = Int64(state.firstVisibleLine)
		entry.position.xOffset = Int64(state.xOffset)
		// The values this build has no engine for yet come from what the session stored, so an
		// untouched restore and capture keeps them (Parameters.cpp:3517-3536).
		let metadata = buffer.sessionViewMetadata(in: view)
		entry.position.scrollWidth = metadata.scrollWidth
		entry.position.offset = metadata.offset
		entry.position.wrapCount = metadata.wrapCount
		entry.mapPosition = metadata.map.facadeValue
		entry.foldStates = state.foldedHeaderLines.map { NSNumber(value: $0) }
		entry.marks = Self.bookmarkedLines(of: buffer).map { NSNumber(value: $0) }
		return entry
	}

	/// `SCI_MARKERNEXT` over marker 20 (`MARK_BOOKMARK`, ScintillaEditView.h:84).
	private static func bookmarkedLines(of buffer: Buffer) -> [Int] {
		let editor = buffer.editor
		let mask = 1 << Self.bookmarkMarker
		var lines: [Int] = []
		var line = editor.send(Sci.SCI_MARKERNEXT, wParam: 0, lParam: mask)
		while line >= 0 {
			lines.append(line)
			line = editor.send(Sci.SCI_MARKERNEXT, wParam: line + 1, lParam: mask)
		}
		return lines
	}

	/// Notepad++'s bookmark marker number (ScintillaEditView.h:84).
	public static let bookmarkMarker = 20

	// MARK: - Launch (VIEW-LAUNCH-1, MAC-LAUNCH-1)

	/// Errors the app shows; a test records them.
	public var reportError: (Error) -> Void = { _ in }

	/// MAC-LAUNCH-1: creates `<settings>/launching` before the session is read.
	public func beginLaunch() throws {
		try directory.createIfNeeded()
		try Data().write(to: directory.launchingMarker)
	}

	/// MAC-LAUNCH-1: removes the marker once the launch finished, whatever it restored.
	public func finishLaunch() {
		try? FileManager.default.removeItem(at: directory.launchingMarker)
	}

	/// MAC-LAUNCH-1: asks whether to reopen the documents of a launch that did not finish. Shift at
	/// launch skips the question and skips reopening, as BBEdit's `STARTUP_BYPASS_MAIN` does.
	///
	/// A "no" makes the whole run behave as `-nosession`: no session load, no `session.xml` write at
	/// quit, no snapshot writes or deletions, so `session.xml` and `backup/` stay byte-identical.
	@discardableResult
	public func shouldReopenDocuments(
		shiftHeld: Bool, ask: (Bool) async -> Bool
	) async -> Bool {
		let interrupted = FileManager.default.fileExists(atPath: directory.launchingMarker.path)
		let reopens: Bool
		if shiftHeld {
			reopens = false
		} else if interrupted {
			reopens = await ask(true)
		} else {
			return true
		}
		if !reopens {
			settings.disablesSessionForThisRun = true
		}
		return reopens
	}

	/// VIEW-LAUNCH-1: reads `session.xml` and puts it into the workspace, then checks every restored
	/// buffer against the disk. Nil when nothing was restored (no session, or this run does not
	/// reopen).
	@discardableResult
	public func restore(into workspace: Workspace) async -> NPCSessionData? {
		defer { finishLaunch() }
		guard !settings.disablesSessionForThisRun else { return nil }
		do {
			guard let session = try self.session.read() else { return nil }
			fileBrowser = session
			try restoreBuffers(of: session, into: workspace)
			await workspace.checkExternalChangesForRestoredSession()
			return session
		} catch {
			reportError(error)
			return nil
		}
	}

	/// Two phases, so a restore that cannot finish changes nothing.
	///
	/// Every document is prepared fresh, deduplicated only against the entries of this same restore,
	/// and the workspace's tab lists are replaced only once every entry has loaded. A live buffer the
	/// session also names is neither reused nor touched: it keeps its text, edits, bookmarks, selection
	/// and references until the restore commits, and a failure releases only the documents prepared
	/// here.
	private func restoreBuffers(of session: NPCSessionData, into workspace: Workspace) throws {
		var prepared: [Buffer] = []
		var mainBuffers: [Buffer] = []
		var subBuffers: [Buffer] = []

		do {
			for view in EditorViewID.allCases {
				let entries = view == .main ? session.mainViewFiles : session.subViewFiles
				for entry in entries {
					guard let buffer = try preparedBuffer(for: entry, in: &prepared, of: workspace)
					else { continue }
					apply(entry, to: buffer, in: view, of: workspace)
					if view == .main {
						mainBuffers.append(buffer)
					} else {
						subBuffers.append(buffer)
					}
				}
			}
		} catch {
			// Only the documents this restore prepared are released; nothing the workspace already had
			// is touched, and no buffer without a view is left in the store.
			for buffer in prepared {
				workspace.store.discard(buffer)
			}
			throw error
		}

		guard !mainBuffers.isEmpty || !subBuffers.isEmpty else {
			for buffer in prepared {
				workspace.store.discard(buffer)
			}
			return
		}
		workspace.adopt(
			main: mainBuffers, mainActiveIndex: session.activeMainIndex,
			sub: subBuffers, subActiveIndex: session.activeSubIndex,
			activeView: session.activeView == 1 ? .sub : .main)
	}

	/// The document for one entry: reused only when this same restore already prepared it (the clone
	/// in the other view), never when the workspace happens to have the file open.
	private func preparedBuffer(
		for entry: NPCSessionFile, in prepared: inout [Buffer], of workspace: Workspace
	) throws -> Buffer? {
		let url = URL(fileURLWithPath: entry.fileName)
		let existing: Buffer?
		if isUntitledEntry(entry) {
			existing = prepared.first { $0.isUntitled && $0.name == entry.fileName }
		} else {
			// The store's own path policy: canonical, and case-insensitive only when the volume is.
			let caseInsensitive = workspace.store.comparesCaseInsensitively(url)
			existing = prepared.first { buffer in
				guard let other = buffer.fileURL else { return false }
				return DocumentPath.same(other, url, caseInsensitive: caseInsensitive)
			}
		}
		if let existing {
			return existing
		}
		guard let made = try makeBuffer(for: entry, in: workspace) else { return nil }
		prepared.append(made)
		return made
	}

	/// Whether a session entry is an untitled buffer: Notepad++'s `new N` name, or the explicit
	/// `untitleTabRenamed` flag a renamed untitled tab writes (Parameters.cpp:4881-4883).
	private func isUntitledEntry(_ entry: NPCSessionFile) -> Bool {
		entry.isUntitledTabRenamed
			|| BufferStore.untitledName(forSessionName: entry.fileName) != nil
	}

	/// `Notepad_plus::loadSession`'s per-file decision (NppIO.cpp:2521-2546).
	private func makeBuffer(for entry: NPCSessionFile, in workspace: Workspace) throws -> Buffer? {
		let untitled = isUntitledEntry(entry)
		let url = URL(fileURLWithPath: entry.fileName)
		let payloadPath = entry.backupFilePath
		let payloadExists =
			settings.isSnapshotMode && !payloadPath.isEmpty
			&& FileManager.default.fileExists(atPath: payloadPath)
		let fileExists = FileManager.default.fileExists(atPath: url.path)
		guard fileExists || payloadExists else { return nil }

		let options = NPCLoadOptions()
		options.defaultCodePage = workspace.store.loadOptions.defaultCodePage
		// A session's code page decides the load; without one the bytes are detected again, which is
		// what `encoding="-1"` means (02-formats/session.md).
		options.forcedCodePage = entry.encoding
		options.detectsEncoding = entry.encoding == -1

		if payloadExists {
			let data = try Data(contentsOf: URL(fileURLWithPath: payloadPath))
			if untitled {
				// An untitled buffer has no file, keeps the name the session stored (a renamed tab's
				// own name included) and Save asks for a path. A load failure is the caller's: it is
				// never retried as a named file.
				let buffer = try workspace.store.openUntitledBuffer(
					named: entry.fileName, contents: data, options: options)
				buffer.markRestoredFromSnapshot()
				buffer.setBackupFilePath(payloadPath)
				return buffer
			}
			let named = try workspace.store.openBuffer(url: url, contents: data, options: options)
			named.markRestoredFromSnapshot()
			named.setBackupFilePath(payloadPath)
			return named
		}
		guard !untitled else { return nil }
		return try workspace.store.openBuffer(url: url, options: options)
	}

	/// Everything a session stores about one file, applied to the buffer and to this view.
	private func apply(
		_ entry: NPCSessionFile, to buffer: Buffer, in view: EditorViewID, of workspace: Workspace
	) {
		let styles = workspace.store.languageStyles
		let language = styles.language(forSessionName: entry.languageName)
		buffer.setLanguageName(language)
		// A value that does not read back as `language` is kept for the next write (M4a T3).
		buffer.setUnreadSessionLanguage(
			styles.sessionName(forLanguage: language) == entry.languageName ? nil : entry.languageName)
		if entry.encoding != -1 {
			buffer.adoptSessionCodePage(entry.encoding)
		}
		buffer.setUserReadOnly(entry.isUserReadOnly)
		buffer.setTabState(isPinned: entry.isPinned, isRTL: entry.isRTL, colour: entry.individualTabColour)
		buffer.setUntitledTabRenamed(entry.isUntitledTabRenamed)
		buffer.setSessionFileTime(
			(UInt64(entry.originalFileLastModifTimestampHigh) << 32)
				| UInt64(entry.originalFileLastModifTimestampLow))

		// Bookmarks are marker 20, one marker per recorded line (Notepad_plus.cpp:6640-6648).
		let editor = buffer.editor
		editor.send(Sci.SCI_MARKERDELETEALL, wParam: SessionController.bookmarkMarker)
		for line in entry.marks {
			editor.send(Sci.SCI_MARKERADD, wParam: line.intValue, lParam: SessionController.bookmarkMarker)
		}

		buffer.setSessionViewMetadata(
			Buffer.SessionViewMetadata(
				scrollWidth: entry.position.scrollWidth,
				offset: entry.position.offset,
				wrapCount: entry.position.wrapCount,
				map: Buffer.SessionMapMetadata(entry.mapPosition)),
			in: view)
		workspace.store.setViewState(
			EditorViewState(
				caretPosition: Int(entry.position.endPos),
				anchorPosition: Int(entry.position.startPos),
				selectionMode: Int(entry.position.selMode),
				firstVisibleLine: Int(entry.position.firstVisibleLine),
				xOffset: Int(entry.position.xOffset),
				foldedHeaderLines: entry.foldStates.map(\.intValue)),
			for: buffer, in: view)
	}

	// MARK: - Writing (VIEW-QUIT-1 step 4)

	@discardableResult
	public func writeSession(of workspace: Workspace) throws -> NPCSessionData {
		let session = captureSession(of: workspace)
		try self.session.write(session)
		return session
	}

	/// VIEW-QUIT-1 step 2: the session is collected **before** anything closes.
	public func captureForQuit(of workspace: Workspace) -> NPCSessionData {
		captureSession(of: workspace)
	}

	/// VIEW-QUIT-1 step 4: the session collected before the close is written, when *Remember current
	/// session* is on and `-nosession` was not given.
	public func writeCaptured(_ session: NPCSessionData) throws {
		guard settings.writesSession else { return }
		try self.session.write(session)
	}

	/// The whole last step, for a caller that did not need the close pass: capture now and write.
	public func finishQuit(writingSessionOf workspace: Workspace) throws {
		guard settings.writesSession else { return }
		_ = try writeSession(of: workspace)
	}
}
