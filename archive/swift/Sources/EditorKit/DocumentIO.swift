import Foundation
import NppCore

/// A file as opened: the bytes Scintilla receives plus everything Notepad++ records about it.
public struct LoadedDocument: Sendable {
	public let url: URL
	public let documentBytes: Data
	public let uniMode: UniMode
	public let codePage: Int
	public let hasBOM: Bool
	/// What `getEOLFormatForm` saw; `unknown` when the file has no line break, and the buffer then
	/// takes the new-document default (Buffer.cpp:2197-2210).
	public let detectedEOL: EOLType
	public let fileSize: Int64
	public let isReadOnly: Bool
	/// The first load block as read, before any conversion: what the first-line language rules look
	/// at on open (LANG-HEAD-1). Upstream's first `fread` fills one block (Buffer.cpp:2239) and
	/// `detectLanguageFromTextBeginning` gets exactly that block (:2278).
	public let leadingBytes: Data
	/// The file the bytes were read from and its folder, taken from the descriptors that read them;
	/// for bytes that did not come from the file (a snapshot payload), what the path names at restore.
	public let binding: FileBinding

	/// Upstream's load block, `blockSize = 128 * 1024 + 4` (Buffer.cpp:56).
	public static let firstBlockSize = 128 * 1024 + 4

	/// Large-file mode starts here (docs/spec/05-encodings.md, "a file of 200 MB").
	public static let largeFileThreshold: Int64 = 200 * 1024 * 1024

	public var isLargeFile: Bool { fileSize >= Self.largeFileThreshold }
}

/// A file or folder as the file system names it: device and inode.
public struct NodeIdentity: Equatable, Sendable {
	let device: Int64
	let inode: UInt64

	init(_ info: stat) {
		device = Int64(info.st_dev)
		inode = UInt64(info.st_ino)
	}
}

/// A file's permission bits and group, taken from the same `fstat` as its identity.
public struct FilePermissions: Equatable, Sendable {
	/// The `0o777` bits.
	let mode: mode_t
	let group: gid_t

	init(_ info: stat) {
		mode = info.st_mode & 0o777
		group = info.st_gid
	}
}

/// The file a save is bound to (VIEW-EXT-1's safety addition, hardening K7, K7.1, K7.2 and K8): the
/// folder and the file, each a device and inode taken from the descriptors that read or wrote the
/// bytes, the file's resolved name in that folder and its permissions; no file in a known folder (a
/// deletion was found, or the path named nothing); or nothing known.
public enum FileBinding: Equatable, Sendable {
	/// No file was read and no path was named (tests). The writer then takes whatever it finds.
	case unknown
	/// No file at the name. `folder` is nil when the folder could not be looked up either: any folder
	/// found later is then a change. `previous` holds the permissions of the file that was found
	/// deleted, whose owner's bits a save recreates it with (K9); nil for a genuinely new file, which
	/// gets `0666 & ~umask` (K8, N6).
	case absent(folder: NodeIdentity?, previous: FilePermissions?)
	/// `name` is the final name resolution gave (a link at the path followed), as the file system's
	/// bytes: another name in the same folder, a hard link to the same file included, is not this
	/// binding (K7.2, N1), and neither is a canonically equivalent spelling with other bytes (K8, N5).
	case file(folder: NodeIdentity, file: NodeIdentity, name: [UInt8], permissions: FilePermissions)

	/// The folder the binding holds, where it holds one.
	var folder: NodeIdentity? {
		switch self {
		case .unknown: nil
		case let .absent(folder, _): folder
		case let .file(folder, _, _, _): folder
		}
	}

	/// What the binding becomes once its file is found deleted: no file, in the same folder, to be
	/// recreated with the permissions the file last had.
	var deleted: FileBinding {
		switch self {
		case .unknown: .absent(folder: nil, previous: nil)
		case .absent: self
		case let .file(folder, _, _, permissions): .absent(folder: folder, previous: permissions)
		}
	}

	/// The destination a Save As panel approved, taken the moment the panel returns: the file the
	/// path names (a link there is followed, as Save follows one, ENC-SAVE-1) in its real folder, or
	/// no file in that folder. Only "no such file" at the final name reads as absent; any other
	/// failure (a folder that cannot be searched, a link that leads nowhere) refuses the destination
	/// rather than leaving it unchecked (hardening K7.1, F4).
	public static func destination(_ url: URL) throws -> FileBinding {
		func refused(_ code: Int32) -> DocumentIOError {
			.writeFailed(path: url.path, reason: String(cString: strerror(code)))
		}
		let folder: DocumentIO.OpenedFolder
		do throws(POSIXError) {
			folder = try DocumentIO.openFolder(of: url, following: true)
		} catch {
			throw refused(error.code.rawValue)
		}
		defer { close(folder.descriptor) }
		var info = stat()
		guard fstatat(folder.descriptor, folder.name, &info, AT_SYMLINK_NOFOLLOW) == 0 else {
			guard errno == ENOENT else { throw refused(errno) }
			return .absent(folder: folder.identity, previous: nil)
		}
		// Resolution follows a link that leads somewhere; one still here leads nowhere.
		guard info.st_mode & S_IFMT != S_IFLNK else { throw refused(ELOOP) }
		return .file(
			folder: folder.identity, file: NodeIdentity(info), name: Array(folder.name.utf8),
			permissions: FilePermissions(info))
	}
}

/// File-level failures. Every one of them leaves the original file untouched.
public enum DocumentIOError: Error, Equatable, LocalizedError {
	case notReadable(path: String, reason: String)
	/// The file exists and its permissions refuse a write.
	case notWritable(path: String)
	/// `volumeAvailableCapacityForImportantUsage` is below the bytes to write (ENC-SAVE-1).
	case notEnoughRoom(path: String, needed: Int64, available: Int64)
	/// The staging directory could not be created beside the target; the app offers Save As.
	case directoryNotWritable(path: String)
	case encodingFailed(reason: String)
	case writeFailed(path: String, reason: String)
	/// The path no longer names the file the save is bound to, or names one where none was bound
	/// (VIEW-EXT-1's safety addition, hardening K7): nothing was written.
	case fileChangedOnDisk(path: String)
	/// The path changed twice during the save, and undoing the swap took out a file that is not the
	/// save's own. Nothing was written to the path; that file is kept at `keptAt`, inside the staging
	/// directory, for the user to recover (hardening K7.1).
	case fileChangedOnDiskKeptAside(path: String, keptAt: String)

	public var errorDescription: String? {
		switch self {
		case let .notReadable(path, reason):
			"“\(path)” could not be read: \(reason)"
		case let .notWritable(path):
			"“\(path)” cannot be saved: the file is read-only."
		case let .notEnoughRoom(path, needed, available):
			"“\(path)” cannot be saved: \(needed) bytes are needed and \(available) are free."
		case let .directoryNotWritable(path):
			"“\(path)” cannot be saved: the folder does not allow a temporary file."
		case let .encodingFailed(reason):
			"The text could not be encoded: \(reason)"
		case let .writeFailed(path, reason):
			"“\(path)” could not be written: \(reason)"
		case let .fileChangedOnDisk(path):
			"“\(path)” was replaced on disk after it was opened. It was not saved."
		case let .fileChangedOnDiskKeptAside(path, keptAt):
			"“\(path)” was replaced on disk twice while it was being saved. It was not saved, and the file "
				+ "found at its place is kept at “\(keptAt)”."
		}
	}
}

/// Reads and writes documents through NppCore, with Notepad++'s encoding decisions and Tessera's
/// atomic replacement (docs/spec/05-encodings.md, ENC-LOAD-1, ENC-SAVE-1 and ENC-EX-3).
@MainActor
public enum DocumentIO {
	/// The points of a load or a save where a test plays another program (hardening K7). An error a
	/// hook throws at `.swap` stands in for the swap's system call failing; a `POSIXError` carries
	/// that call's errno.
	enum Step: Sendable {
		/// A load read the bytes and took their binding.
		case read
		/// A save is about to resolve the path.
		case resolving
		/// The path is resolved to a real folder and a final name, and the folder is about to be opened
		/// without following any link; a `POSIXError` a hook throws stands in for the open's errno.
		case folderResolved
		/// The path is resolved and its folder opened; nothing has been compared yet.
		case resolved
		/// The folder's volume is asked whether it enforces ownership; a `POSIXError(.ENOTSUP)` a hook
		/// throws stands in for a volume that ignores it (`MNT_IGNORE_OWNERSHIP`).
		case volume
		/// The staging directory was created by name and is about to be opened.
		case stagingCreated
		/// The staged file was created and is about to lose any ACL it was given; only a hook can give it
		/// one here, because the staging directory's own ACL was cleared first.
		case stagedFileCreated
		/// The bytes are written to the staged file, which is about to be fsynced; a `POSIXError` a hook
		/// throws stands in for `fsync`'s errno.
		case syncing
		/// The bytes are durable in the staging directory, before the original's metadata is copied.
		case staged
		/// Immediately before the original's group is given to the staged file; a `POSIXError` a hook
		/// throws stands in for `fchown`'s errno.
		case group
		/// Immediately before the swap, or the exclusive rename of a new file.
		case swap
		/// The swap took out another file and is about to be undone.
		case undoing
		/// The file is in place; the staging directory is removed right after.
		case written
	}
	typealias StepHook = (Step) throws -> Void

	// MARK: - Load

	/// Reads `url` and turns its bytes into document bytes the way Notepad++ opens a file.
	public static func load(url: URL, options: NPCLoadOptions = NPCLoadOptions()) throws -> LoadedDocument {
		try load(url: url, options: options, step: nil)
	}

	/// The bytes and the binding come from descriptors: the real folder, opened without following any
	/// link, and the file opened from it. What the buffer holds is what it is bound to, whatever the
	/// path names a moment later (hardening K7, finding 4; K7.1, F1).
	static func load(url: URL, options: NPCLoadOptions, step: StepHook?) throws -> LoadedDocument {
		func failure(_ reason: String) -> DocumentIOError {
			.notReadable(path: url.path, reason: reason)
		}
		let folder: OpenedFolder
		do throws(POSIXError) {
			folder = try openFolder(of: url, following: true)
		} catch {
			throw failure(String(cString: strerror(error.code.rawValue)))
		}
		defer { close(folder.descriptor) }
		// O_NONBLOCK: a FIFO at the path must not hang the main actor; it is refused below.
		let descriptor = openat(
			folder.descriptor, folder.name, O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC)
		guard descriptor >= 0 else { throw failure(String(cString: strerror(errno))) }
		defer { close(descriptor) }
		var info = stat()
		guard fstat(descriptor, &info) == 0 else { throw failure(String(cString: strerror(errno))) }
		guard info.st_mode & S_IFMT == S_IFREG else { throw failure("it is not a regular file") }
		// O_NONBLOCK also applies to every later read (open(2)); a regular file reads blocking, so a
		// file the system has to bring back first (an evicted iCloud file) is read whole.
		let flags = fcntl(descriptor, F_GETFL)
		guard flags >= 0, fcntl(descriptor, F_SETFL, flags & ~O_NONBLOCK) == 0 else {
			throw failure(String(cString: strerror(errno)))
		}

		var data = Data(capacity: Int(info.st_size))
		var chunk = [UInt8](repeating: 0, count: 1 << 20)
		while true {
			let count = chunk.withUnsafeMutableBytes { read(descriptor, $0.baseAddress, $0.count) }
			if count < 0 {
				if errno == EINTR { continue }
				throw failure(String(cString: strerror(errno)))
			}
			if count == 0 { break }
			data.append(contentsOf: chunk[0..<count])
		}
		try step?(.read)
		return try load(
			data: data, url: url, options: options,
			binding: .file(
				folder: folder.identity, file: NodeIdentity(info), name: Array(folder.name.utf8),
				permissions: FilePermissions(info)))
	}

	/// The same load for bytes that did not come from `url` itself: a snapshot payload restored
	/// under the file's own name (VIEW-LAUNCH-1). No file was read, so the binding is what the path
	/// names at restore; when that cannot be found out, no file, so a file found later is a change
	/// (hardening K7.1).
	public static func load(
		data: Data, url: URL, options: NPCLoadOptions = NPCLoadOptions()
	) throws -> LoadedDocument {
		try load(
			data: data, url: url, options: options,
			binding: (try? FileBinding.destination(url)) ?? .absent(folder: nil, previous: nil))
	}

	private static func load(
		data: Data, url: URL, options: NPCLoadOptions, binding: FileBinding
	) throws -> LoadedDocument {
		let result: NPCLoadResult
		do {
			result = try NPCEncoding.loadBytes(data, options: options)
		} catch let failure as DocumentIOError {
			throw failure
		} catch {
			throw DocumentIOError.encodingFailed(reason: (error as NSError).localizedDescription)
		}

		return LoadedDocument(
			url: url,
			documentBytes: result.documentBytes,
			uniMode: UniMode(result.uniMode),
			codePage: result.codePage,
			hasBOM: result.hasBOM,
			detectedEOL: EOLType(result.eol),
			fileSize: Int64(data.count),
			isReadOnly: !FileManager.default.isWritableFile(atPath: url.resolvingSymlinksInPath().path),
			leadingBytes: Data(data.prefix(LoadedDocument.firstBlockSize)),
			binding: binding)
	}

	// MARK: - Save

	/// The exact bytes Notepad++ would write for this document.
	public static func fileBytes(
		documentBytes: Data, uniMode: UniMode, codePage: Int
	) throws -> Data {
		do {
			return try NPCEncoding.fileBytes(
				forDocument: documentBytes, uniMode: uniMode.facadeValue, codePage: codePage)
		} catch let failure as DocumentIOError {
			throw failure
		} catch {
			throw DocumentIOError.encodingFailed(reason: (error as NSError).localizedDescription)
		}
	}

	/// Encodes the document and writes it to `url`, bound to `binding`; returns the binding of the
	/// file it wrote. See `writeAtomically`.
	@discardableResult
	static func save(
		documentBytes: Data, uniMode: UniMode, codePage: Int, to url: URL,
		binding: FileBinding = .unknown, step: StepHook? = nil
	) throws -> FileBinding {
		let bytes = try fileBytes(documentBytes: documentBytes, uniMode: uniMode, codePage: codePage)
		return try writeAtomically(bytes, to: url, binding: binding, step: step)
	}

	/// What the volume says about free space. `unknown` means it did not answer, and then there is
	/// no check — Buffer.cpp:1546-1557 only refuses when the query itself succeeded.
	public enum FreeSpace: Equatable, Sendable {
		case reported(Int64)
		case unknown
	}

	/// The volume's free space from the two values macOS reports, which a test can supply.
	///
	/// `volumeAvailableCapacityForImportantUsage` is 0 — not nil — on volumes that do not report it
	/// (NFS and autofs mounts), so a 0 there means "no answer" and `volumeAvailableCapacity` decides;
	/// when neither value exists there is no check, exactly as when `getDiskFreeSpaceWithTimeout`
	/// fails in Notepad++ (Buffer.cpp:1540-1560).
	public static func freeSpace(importantUsage: Int64?, plain: Int64?) -> FreeSpace {
		if let importantUsage, importantUsage > 0 {
			return .reported(importantUsage)
		}
		guard let plain else { return .unknown }
		return .reported(plain)
	}

	/// The writer every save goes through (ENC-EX-3, VIEW-EXT-1's safety addition, hardening K7, K7.1
	/// and K7.2).
	///
	/// Notepad++ truncates and rewrites the target. Tessera never does, and never trusts a path twice:
	/// 1. The path is resolved once, to a real folder and a final name (a link at the name is followed,
	///    ENC-SAVE-1; for a kept deletion the name is taken as written). The folder is opened without
	///    following any link and must be the bound folder, and the name must be the bound name;
	///    everything after goes through its descriptor.
	/// 2. The entry at the name is opened without following and must be the bound file (`unknown`:
	///    whatever is there, checked again at the swap); a mismatch is `fileChangedOnDisk`.
	/// 3. The bytes go into `doc` inside a private staging directory (0700, this user's, empty when
	///    opened, ACL cleared before anything is created in it), are fsynced, then get the original's
	///    mode, ACL, extended attributes, flags and creation date.
	/// 4. `renameatx_np(RENAME_SWAP)` swaps it in; the entry swapped out must be the bound file, or the
	///    swap is undone and nothing the racer put there is lost. A new file goes in with
	///    `RENAME_EXCL`. A volume without either (ENOTSUP), or one that ignores ownership (where the
	///    staging directory isolates nothing), gets one more check, then `renameat`.
	/// 5. Cleanup removes `doc` only when it is the entry the save expects there: the staged file, or
	///    the bound original once the swap was verified. Anything else stays, with the staging
	///    directory, and the error names it.
	///
	/// Free space, read-only and directory refusals come before anything is created. `freeSpace`
	/// lets a test supply the volume's answer, `volumeFlags` its `statfs` flags (nil: `fstatfs` on
	/// the folder), and `stagingOwner` the owner the staging directory must have (nil: this user).
	@discardableResult
	static func writeAtomically(
		_ bytes: Data, to url: URL, binding: FileBinding = .unknown, freeSpace: FreeSpace? = nil,
		volumeFlags: UInt32? = nil, stagingOwner: uid_t? = nil, step: StepHook? = nil
	) throws -> FileBinding {
		let path = url.path
		let changed = DocumentIOError.fileChangedOnDisk(path: path)
		func failure(_ code: Int32) -> DocumentIOError {
			.writeFailed(path: path, reason: String(cString: strerror(code)))
		}

		try step?(.resolving)
		let folder: OpenedFolder
		do throws(POSIXError) {
			if case .absent = binding {
				folder = try openFolder(of: url, following: false, step: step)
			} else {
				folder = try openFolder(of: url, following: true, step: step)
			}
		} catch {
			// ELOOP: a link appeared in the resolved path after resolution.
			throw error.code == .ELOOP ? changed : failure(error.code.rawValue)
		}
		defer { close(folder.descriptor) }
		try step?(.resolved)
		// The folder before anything else: a hard link to the bound file in another folder has the
		// file's identity, but not the folder's (K7.1, F1).
		if binding != .unknown, binding.folder != folder.identity {
			throw changed
		}
		let name = folder.name
		// Then the name, byte for byte: in the bound folder, a link put at the path for resolution to
		// follow, then taken away, would otherwise name another hard link to the bound file (K7.2, N1),
		// and a `String` comparison would let a canonically equivalent spelling pass (K8, N5).
		if case let .file(_, _, boundName, _) = binding, boundName != Array(name.utf8) {
			throw changed
		}

		// The entry at the name, never followed: a link here is not the one resolution followed.
		var originalInfo = stat()
		let original = openat(folder.descriptor, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
		if original < 0, errno != ENOENT {
			// ELOOP: a link that resolution did not follow (dangling, or planted after it).
			throw errno == ELOOP ? changed : failure(errno)
		}
		defer { if original >= 0 { close(original) } }
		if original >= 0, fstat(original, &originalInfo) != 0 {
			throw failure(errno)
		}

		/// The file the swap must take out; nil when no file may be at the name.
		let expected: NodeIdentity?
		switch (binding, original >= 0) {
		case (.absent, false), (.unknown, false):
			expected = nil
		case (.unknown, true):
			expected = NodeIdentity(originalInfo)
		case let (.file(_, file, _, _), true) where file == NodeIdentity(originalInfo):
			expected = file
		default:
			throw changed
		}

		if original >= 0 {
			// A directory would be swapped for the file and lost; nothing else is a document either.
			guard originalInfo.st_mode & S_IFMT == S_IFREG,
				faccessat(folder.descriptor, name, W_OK, 0) == 0
			else {
				throw DocumentIOError.notWritable(path: path)
			}
		}
		if case let .reported(available) =
			freeSpace ?? volumeFreeSpace(of: URL(fileURLWithPath: folder.path, isDirectory: true)),
			available < Int64(bytes.count)
		{
			throw DocumentIOError.notEnoughRoom(
				path: path, needed: Int64(bytes.count), available: available)
		}

		// A volume that ignores ownership treats every user as the owner of every file, so the
		// staging directory isolates nothing: such a volume saves as one without the swap (K7.2, N4).
		let ignoresOwnership: Bool
		do {
			try step?(.volume)
			let flags: UInt32
			if let volumeFlags {
				flags = volumeFlags
			} else {
				var volume = statfs()
				guard fstatfs(folder.descriptor, &volume) == 0 else { throw failure(errno) }
				flags = volume.f_flags
			}
			ignoresOwnership = flags & UInt32(MNT_IGNORE_OWNERSHIP) != 0
		} catch let error as POSIXError where error.code == .ENOTSUP {
			ignoresOwnership = true
		}

		let stageName = ".tessera-\(UUID().uuidString)"
		let stage = try makeStagingDirectory(
			in: folder.descriptor, named: stageName, folderPath: url.deletingLastPathComponent().path,
			owner: stagingOwner, step: step)
		/// The entry cleanup may remove from the staging directory: the one the save expects there.
		var removable: NodeIdentity?
		/// An entry that is not the save's own is in the staging directory: both stay.
		var keepsStage = false
		defer {
			if keepsStage {
				close(stage)
			} else {
				if let removable, identity(of: "doc", in: stage) == removable {
					unlinkat(stage, "doc", 0)
				}
				removeStagingDirectory(stage, named: stageName, in: folder.descriptor)
			}
		}

		// A kept deletion comes back owner-only: the owner's bits of the mode its file last had, the
		// folder's group, no ACL (hardening K9, G1, G2). The moved file's current ACL and mode cannot
		// be read, so nothing it had may widen access: renaming a file away is no permission to read
		// its next version.
		let previous: FilePermissions? = if case let .absent(_, previous) = binding { previous } else { nil }
		// A genuinely new file is created 0666 so the umask applies as a plain create would; the
		// staging directory, not the mode, keeps it private until it is in place. Any other gets its
		// bits by `fchmod` below, which the umask does not narrow.
		let staged = try createStagedFile(
			in: stage, mode: original >= 0 || previous != nil ? 0o600 : 0o666, path: path)
		removable = staged.identity
		defer { close(staged.descriptor) }
		try step?(.stagedFileCreated)
		try clearInheritedACL(of: staged.descriptor, path: path)
		// The original's ACL goes on before any byte (hardening K10, N4): on a volume that ignores
		// ownership it is all that keeps another user out of the staged file. The write goes through
		// the descriptor already open, which the new ACL does not re-check.
		if original >= 0 {
			// ENOENT: the original has no ACL, and the staged file's is already empty.
			if let acl = acl_get_fd_np(original, ACL_TYPE_EXTENDED) {
				defer { acl_free(UnsafeMutableRawPointer(acl)) }
				guard acl_set_fd_np(staged.descriptor, acl, ACL_TYPE_EXTENDED) == 0 else {
					throw failure(errno)
				}
			} else if errno != ENOENT, errno != ENOTSUP {
				throw failure(errno)
			}
		}
		try writeAll(bytes, toDescriptor: staged.descriptor, path: path)
		/// `fsync`'s result, or the hook's stand-in errno.
		func sync() throws -> Int32 {
			do {
				try step?(.syncing)
			} catch let error as POSIXError {
				errno = error.code.rawValue
				return -1
			}
			return fsync(staged.descriptor)
		}
		var writtenInfo = stat()
		guard try sync() == 0, fstat(staged.descriptor, &writtenInfo) == 0 else {
			throw failure(errno)
		}
		// A volume that numbers files by their first cluster (FAT) gives the file its identity only
		// once it holds bytes, and another one once it is renamed: the identity is read again here and
		// after publication.
		let written = NodeIdentity(writtenInfo)
		removable = written
		try step?(.staged)
		if original >= 0 {
			try copyMetadata(
				from: original, info: originalInfo, to: staged.descriptor, path: path, step: step)
		} else if let previous {
			guard fchmod(staged.descriptor, previous.mode & 0o700) == 0 else { throw failure(errno) }
		}

		/// The swap step's errno: the hook's stand-in when it throws one, the system call's otherwise;
		/// ENOTSUP, without the call, on a volume that ignores ownership.
		func rename(_ flags: Int32) throws -> Int32 {
			do {
				try step?(.swap)
			} catch let error as POSIXError {
				return error.code.rawValue
			} catch {
				throw DocumentIOError.writeFailed(path: path, reason: "\(error)")
			}
			if ignoresOwnership { return ENOTSUP }
			return renameatx_np(stage, "doc", folder.descriptor, name, UInt32(flags)) == 0 ? 0 : errno
		}
		/// A volume without the swap: the name is checked once more through the folder's descriptor,
		/// then renamed over. The window between the two calls is the one VIEW-EXT-1's limits name.
		func checkedRename() throws {
			guard identity(of: name, in: folder.descriptor) == expected,
				expected != nil || errno == ENOENT
			else {
				throw changed
			}
			guard renameat(stage, "doc", folder.descriptor, name) == 0 else { throw failure(errno) }
		}

		if let expected {
			switch try rename(RENAME_SWAP) {
			case 0:
				guard identity(of: "doc", in: stage) == expected else {
					// Not the bound file: put it back. The undo exchanges whatever is at the name by
					// then, so only the save's own file coming back proves it worked (K7.1, F3).
					try step?(.undoing)
					if renameatx_np(stage, "doc", folder.descriptor, name, UInt32(RENAME_SWAP)) == 0,
						identity(of: "doc", in: stage) == written
					{
						throw changed
					}
					keepsStage = true
					throw DocumentIOError.fileChangedOnDiskKeptAside(
						path: path,
						keptAt: ((folder.path as NSString).appendingPathComponent(stageName) as NSString)
							.appendingPathComponent("doc"))
				}
				removable = expected
			case ENOTSUP:
				try checkedRename()
			case let code:
				throw failure(code)
			}
		} else {
			switch try rename(RENAME_EXCL) {
			case 0: break
			case EEXIST: throw changed
			case ENOTSUP: try checkedRename()
			case let code: throw failure(code)
			}
		}
		var publishedInfo = stat()
		guard fstat(staged.descriptor, &publishedInfo) == 0 else { throw failure(errno) }
		try step?(.written)
		return .file(
			folder: folder.identity, file: NodeIdentity(publishedInfo), name: Array(name.utf8),
			permissions: FilePermissions(publishedInfo))
	}

	/// The empty file the user agreed to create at a path that named nothing (VIEW-OPEN-1 step 2):
	/// created `O_CREAT | O_EXCL | O_NOFOLLOW` in the real folder, so an entry that appeared while the
	/// question was open is not touched (EEXIST is no error: the caller opens what is there). Mode
	/// `0666 & ~umask`, as a plain create (hardening K7.2, N3).
	static func createMissingFile(at url: URL) throws {
		func failure(_ code: Int32) -> DocumentIOError {
			.writeFailed(path: url.path, reason: String(cString: strerror(code)))
		}
		let folder: OpenedFolder
		do throws(POSIXError) {
			folder = try openFolder(of: url, following: false)
		} catch {
			throw failure(error.code.rawValue)
		}
		defer { close(folder.descriptor) }
		let descriptor = openat(
			folder.descriptor, folder.name, O_CREAT | O_EXCL | O_NOFOLLOW | O_WRONLY | O_CLOEXEC, 0o666)
		guard descriptor >= 0 else {
			guard errno == EEXIST else { throw failure(errno) }
			return
		}
		close(descriptor)
	}

	/// A folder resolved once and opened: its descriptor (search only, so a folder that can be searched
	/// but not listed still works), its identity and real path, and the final name in it.
	struct OpenedFolder {
		let descriptor: Int32
		let identity: NodeIdentity
		let path: String
		let name: String
	}

	/// Resolves `url` once to a real folder and a final name, and opens the folder with
	/// `O_NOFOLLOW_ANY`: the resolved path holds no link, so a link put anywhere in it afterwards
	/// fails the open (ELOOP) instead of being followed. `following` is false for a kept deletion and
	/// a Save As onto nothing: the name is then taken as written, so an entry planted there is a
	/// change, never a link to follow. A name that resolves to nothing is taken as written too.
	nonisolated static func openFolder(
		of url: URL, following: Bool, step: StepHook? = nil
	) throws(POSIXError) -> OpenedFolder {
		func posix(_ code: Int32) -> POSIXError {
			POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
		}
		func real(_ path: String) -> String? {
			guard let resolved = realpath(path, nil) else { return nil }
			defer { free(resolved) }
			return String(cString: resolved)
		}
		let folderPath: String
		let name: String
		if following, let target = real(url.path) {
			let resolved = target as NSString
			(folderPath, name) = (resolved.deletingLastPathComponent, resolved.lastPathComponent)
		} else {
			guard let folder = real(url.deletingLastPathComponent().path) else { throw posix(errno) }
			(folderPath, name) = (folder, url.lastPathComponent)
		}
		if let step {
			do {
				try step(.folderResolved)
			} catch {
				throw error as? POSIXError ?? posix(EIO)
			}
		}
		let descriptor = open(folderPath, O_SEARCH | O_NOFOLLOW_ANY | O_CLOEXEC)
		guard descriptor >= 0 else { throw posix(errno) }
		var info = stat()
		guard fstat(descriptor, &info) == 0 else {
			let code = errno
			close(descriptor)
			throw posix(code)
		}
		return OpenedFolder(
			descriptor: descriptor, identity: NodeIdentity(info), path: folderPath, name: name)
	}

	/// The identity of the entry `name` in `directory`, never followed; nil when there is none (or it
	/// cannot be read: `errno` says which).
	private static func identity(of name: String, in directory: Int32) -> NodeIdentity? {
		var info = stat()
		return fstatat(directory, name, &info, AT_SYMLINK_NOFOLLOW) == 0 ? NodeIdentity(info) : nil
	}

	/// The volume's answer for `directory`: the important-usage value when it is positive, otherwise
	/// the plain one, and `unknown` when the volume reports neither.
	private static func volumeFreeSpace(of directory: URL) -> FreeSpace {
		let values = try? directory.resourceValues(forKeys: [
			.volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityKey,
		])
		return freeSpace(
			importantUsage: values?.volumeAvailableCapacityForImportantUsage,
			plain: values?.volumeAvailableCapacity.map(Int64.init))
	}

	// MARK: - The staging directory

	/// Creates the save's private directory in `folder` and returns its descriptor.
	///
	/// `mkdirat` never follows and fails on any existing entry, a planted link included. The
	/// directory is opened `O_NOFOLLOW`, must be a directory this user owns and must be empty (not
	/// another directory swapped in between the two calls, whose contents the save would otherwise
	/// clean up; K7.1, F2), and loses any ACL it inherited before anything is created inside it.
	/// From then on nobody else can look a name up in it, so nobody can open, read or replace the
	/// staged file by name, and a descriptor opened on the directory before the clear cannot look one
	/// up either (hardening K7, findings 2 and 3). `owner` is the owner it must have; nil, this user
	/// (a test, which cannot give a directory away, names another one).
	static func makeStagingDirectory(
		in folder: Int32, named name: String, folderPath: String, owner: uid_t? = nil,
		step: StepHook? = nil
	) throws -> Int32 {
		let path = (folderPath as NSString).appendingPathComponent(name)
		guard mkdirat(folder, name, 0o700) == 0 else {
			if errno == EEXIST {
				throw DocumentIOError.writeFailed(path: path, reason: "the name is already taken")
			}
			throw DocumentIOError.directoryNotWritable(path: folderPath)
		}
		try step?(.stagingCreated)
		let stage = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
		var info = stat()
		guard stage >= 0, fstat(stage, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
			info.st_uid == owner ?? geteuid(), isEmptyDirectory(stage)
		else {
			if stage >= 0 { close(stage) }
			throw DocumentIOError.writeFailed(path: path, reason: "the staging directory was replaced")
		}
		do {
			try clearInheritedACL(of: stage, path: path)
			// mkdirat masks the mode with the umask; the directory must be exactly 0700.
			guard fchmod(stage, 0o700) == 0 else {
				throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
			}
		} catch {
			removeStagingDirectory(stage, named: name, in: folder)
			throw error
		}
		return stage
	}

	/// Whether `directory` holds no entry besides `.` and `..`, listed through a descriptor of its own
	/// so the caller's keeps its offset.
	private static func isEmptyDirectory(_ directory: Int32) -> Bool {
		let listing = openat(directory, ".", O_RDONLY | O_DIRECTORY | O_CLOEXEC)
		guard listing >= 0, let stream = fdopendir(listing) else {
			if listing >= 0 { close(listing) }
			return false
		}
		defer { closedir(stream) }
		while let entry = readdir(stream) {
			let name = withUnsafeBytes(of: entry.pointee.d_name) { raw in
				String(decoding: raw.prefix(Int(entry.pointee.d_namlen)), as: UTF8.self)
			}
			if name != ".", name != ".." { return false }
		}
		return true
	}

	/// Removes the staging directory by name only while the name is still this directory, then closes
	/// it. A racer's entry at that name is left alone.
	private static func removeStagingDirectory(_ stage: Int32, named name: String, in folder: Int32) {
		var own = stat()
		var named = stat()
		if fstat(stage, &own) == 0, fstatat(folder, name, &named, AT_SYMLINK_NOFOLLOW) == 0,
			own.st_dev == named.st_dev, own.st_ino == named.st_ino
		{
			unlinkat(folder, name, AT_REMOVEDIR)
		}
		close(stage)
	}

	/// Creates `doc` in the staging directory with `O_CREAT | O_EXCL | O_NOFOLLOW` and returns its
	/// descriptor and identity, taken before anything else can happen to it: from then on cleanup knows
	/// which entry is the save's own.
	private static func createStagedFile(
		in stage: Int32, mode: mode_t, path: String
	) throws -> (descriptor: Int32, identity: NodeIdentity) {
		let descriptor = openat(
			stage, "doc", O_CREAT | O_EXCL | O_NOFOLLOW | O_WRONLY | O_CLOEXEC, mode)
		guard descriptor >= 0 else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		var info = stat()
		guard fstat(descriptor, &info) == 0 else {
			let code = errno
			close(descriptor)
			unlinkat(stage, "doc", 0)
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(code)))
		}
		return (descriptor, NodeIdentity(info))
	}

	/// The original's extended attributes (`fcopyfile`), group, permission bits, hidden and no-dump
	/// flags, and creation date, onto the staged file: with the ACL, set before the bytes (K10), what
	/// `replaceItemAt` kept. The ACL is copied whole, entries the original inherited included, which
	/// `COPYFILE_ACL` leaves out. Not
	/// `COPYFILE_STAT`, which would also give the new file the original's modification time. A volume
	/// without ACLs or extended attributes answers ENOTSUP and has nothing to keep; the creation
	/// date is kept where the volume takes it.
	private static func copyMetadata(
		from original: Int32, info: stat, to staged: Int32, path: String, step: StepHook?
	) throws {
		func failure() -> DocumentIOError {
			.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		guard fcopyfile(original, staged, nil, copyfile_flags_t(COPYFILE_XATTR)) == 0 || errno == ENOTSUP
		else {
			throw failure()
		}
		try keepPermissions(FilePermissions(info), on: staged, path: path, step: step)
		let flags = info.st_flags & UInt32(UF_NODUMP | UF_HIDDEN)
		guard flags == 0 || fchflags(staged, flags) == 0 else { throw failure() }
		var list = attrlist()
		list.bitmapcount = u_short(ATTR_BIT_MAP_COUNT)
		list.commonattr = attrgroup_t(ATTR_CMN_CRTIME)
		var created = info.st_birthtimespec
		_ = fsetattrlist(staged, &list, &created, MemoryLayout<timespec>.size, 0)
	}

	/// The group and permission bits of the file the save replaces onto the staged file, by `fchmod`
	/// so the umask does not narrow them.
	///
	/// The group is kept where the user belongs to it (a new file takes the folder's). Where it cannot
	/// be (EPERM: the user is not in it; ENOTSUP: the volume has no owners) the staged file keeps the
	/// folder's group, which must not gain the original group's access (K7.1, F5); nor may the
	/// original group's members, whom a group without access excluded, read it through "other" once
	/// the group is another: only the owner's bits stay (K7.2, N2).
	private static func keepPermissions(
		_ permissions: FilePermissions, on staged: Int32, path: String, step: StepHook?
	) throws {
		func failure() -> DocumentIOError {
			.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		/// `fchown`'s result, or the hook's stand-in errno.
		func chownGroup() throws -> Int32 {
			do {
				try step?(.group)
			} catch let error as POSIXError {
				errno = error.code.rawValue
				return -1
			}
			return fchown(staged, uid_t.max, permissions.group)
		}
		var stagedInfo = stat()
		guard fstat(staged, &stagedInfo) == 0 else { throw failure() }
		var mode = permissions.mode
		if stagedInfo.st_gid != permissions.group, try chownGroup() != 0 {
			guard errno == EPERM || errno == ENOTSUP else { throw failure() }
			mode &= 0o700
		}
		guard fchmod(staged, mode) == 0 else { throw failure() }
	}

	/// A directory's inheritable ACL entries are copied onto every new item, and they grant access
	/// beside the mode: an empty ACL removes them (hardening K2). A volume without ACLs (FAT, ExFAT)
	/// answers ENOTSUP: nothing was inherited, so the save goes on. `setACL` exists so the test can
	/// reach the refusals a local volume never gives.
	static func clearInheritedACL(
		of descriptor: Int32, path: String,
		setACL: (Int32, acl_t) -> Int32 = { acl_set_fd($0, $1) }
	) throws {
		guard let emptyACL = acl_init(0) else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		defer { acl_free(UnsafeMutableRawPointer(emptyACL)) }
		guard setACL(descriptor, emptyACL) == 0 || errno == ENOTSUP else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
	}

	/// Writes every byte of `bytes` to `descriptor`, retrying the interrupted writes. A zero or
	/// negative result is a failure: the caller cleans up. The snapshot writer uses it too.
	static func writeAll(_ bytes: Data, toDescriptor descriptor: Int32, path: String) throws {
		try bytes.withUnsafeBytes { rawBuffer in
			var offset = 0
			while offset < rawBuffer.count {
				let written = write(
					descriptor, rawBuffer.baseAddress!.advanced(by: offset), rawBuffer.count - offset)
				if written < 0 {
					if errno == EINTR {
						continue
					}
					throw DocumentIOError.writeFailed(
						path: path, reason: String(cString: strerror(errno)))
				}
				guard written > 0 else {
					throw DocumentIOError.writeFailed(path: path, reason: "the write returned 0")
				}
				offset += written
			}
		}
	}

	// MARK: - Conversions for the Encoding menu

	/// Converts raw bytes in a code page into the UTF-8 a document holds.
	public static func documentBytes(fromBytes bytes: Data, codePage: Int) throws -> Data {
		do {
			return try NPCEncoding.documentBytes(fromBytes: bytes, codePage: codePage)
		} catch {
			throw DocumentIOError.encodingFailed(
				reason: (error as NSError).localizedDescription)
		}
	}

	/// Converts a document's UTF-8 into bytes of a code page; unmappable characters become "?".
	public static func bytes(fromDocumentBytes documentBytes: Data, codePage: Int) throws -> Data {
		do {
			return try NPCEncoding.bytes(fromDocumentBytes: documentBytes, codePage: codePage)
		} catch {
			throw DocumentIOError.encodingFailed(
				reason: (error as NSError).localizedDescription)
		}
	}
}
