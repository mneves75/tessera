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
	/// The file the bytes were read from, taken from the descriptor that read them; `unknown` when
	/// they did not come from the file (a snapshot payload).
	public let binding: FileBinding

	/// Upstream's load block, `blockSize = 128 * 1024 + 4` (Buffer.cpp:56).
	public static let firstBlockSize = 128 * 1024 + 4

	/// Large-file mode starts here (docs/spec/05-encodings.md, "a file of 200 MB").
	public static let largeFileThreshold: Int64 = 200 * 1024 * 1024

	public var isLargeFile: Bool { fileSize >= Self.largeFileThreshold }
}

/// The file a save is bound to (VIEW-EXT-1's safety addition, hardening K7): a device and inode
/// taken from the descriptor that read or wrote the bytes, no file at all (a deletion was found, or
/// the path named nothing), or nothing known (bytes that came from no file).
public enum FileBinding: Equatable, Sendable {
	case unknown
	case absent
	case file(device: Int64, inode: UInt64)

	init(_ info: stat) {
		self = .file(device: Int64(info.st_dev), inode: UInt64(info.st_ino))
	}

	/// The destination a Save As panel approved, taken the moment the panel returns: the file the
	/// path names (a link there is followed, as Save follows one, ENC-SAVE-1), `absent` when nothing
	/// is there, and `unknown` when the folder cannot be searched.
	public static func destination(_ url: URL) -> FileBinding {
		var info = stat()
		if stat(url.path, &info) == 0 {
			return FileBinding(info)
		}
		return errno == ENOENT || errno == ENOTDIR ? .absent : .unknown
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
		/// The bytes are durable in the staging directory, before the original's metadata is copied.
		case staged
		/// Immediately before the swap, or the exclusive rename of a new file.
		case swap
		/// The file is in place; the staging directory is removed right after.
		case written
	}
	typealias StepHook = (Step) throws -> Void

	// MARK: - Load

	/// Reads `url` and turns its bytes into document bytes the way Notepad++ opens a file.
	public static func load(url: URL, options: NPCLoadOptions = NPCLoadOptions()) throws -> LoadedDocument {
		try load(url: url, options: options, step: nil)
	}

	/// The bytes and the binding come from one descriptor: what the buffer holds is what it is bound
	/// to, whatever the path names a moment later (hardening K7, finding 4).
	static func load(url: URL, options: NPCLoadOptions, step: StepHook?) throws -> LoadedDocument {
		func failure(_ reason: String) -> DocumentIOError {
			.notReadable(path: url.path, reason: reason)
		}
		// O_NONBLOCK: a FIFO at the path must not hang the main actor; it is refused below.
		let descriptor = open(url.path, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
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
		return try load(data: data, url: url, options: options, binding: FileBinding(info))
	}

	/// The same load for bytes that did not come from `url` itself: a snapshot payload restored
	/// under the file's own name (VIEW-LAUNCH-1). No file was read, so the binding is `unknown`.
	public static func load(
		data: Data, url: URL, options: NPCLoadOptions = NPCLoadOptions()
	) throws -> LoadedDocument {
		try load(data: data, url: url, options: options, binding: .unknown)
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

	/// The writer every save goes through (ENC-EX-3, VIEW-EXT-1's safety addition, hardening K7).
	///
	/// Notepad++ truncates and rewrites the target. Tessera never does, and never trusts a path twice:
	/// 1. The path is resolved once, to a real folder and a final name (a link at the name is followed,
	///    ENC-SAVE-1; for a kept deletion the name is taken as written). The folder is opened, and
	///    everything after goes through that descriptor.
	/// 2. The entry at the name is opened without following and must be the bound file (`unknown`:
	///    whatever is there, checked again at the swap); a mismatch is `fileChangedOnDisk`.
	/// 3. The bytes go into `doc` inside a private staging directory (0700, this user's, ACL cleared
	///    before anything is created in it), are fsynced, then get the original's mode, ACL, extended
	///    attributes, flags and creation date.
	/// 4. `renameatx_np(RENAME_SWAP)` swaps it in; the entry swapped out must be the bound file, or the
	///    swap is undone and nothing the racer put there is lost. A new file goes in with
	///    `RENAME_EXCL`. A volume without either (ENOTSUP) gets one more check, then `renameat`.
	///
	/// Free space, read-only and directory refusals come before anything is created. `freeSpace`
	/// lets a test supply the volume's answer.
	@discardableResult
	static func writeAtomically(
		_ bytes: Data, to url: URL, binding: FileBinding = .unknown, freeSpace: FreeSpace? = nil,
		step: StepHook? = nil
	) throws -> FileBinding {
		let path = url.path
		let changed = DocumentIOError.fileChangedOnDisk(path: path)
		func failure(_ code: Int32) -> DocumentIOError {
			.writeFailed(path: path, reason: String(cString: strerror(code)))
		}

		try step?(.resolving)
		let (folderPath, name) = try resolve(url, following: binding != .absent)
		let folder = open(folderPath, O_RDONLY | O_DIRECTORY | O_CLOEXEC)
		guard folder >= 0 else { throw failure(errno) }
		defer { close(folder) }

		// The entry at the name, never followed: a link here is not the one resolution followed.
		var originalInfo = stat()
		let original = openat(folder, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
		if original < 0, errno != ENOENT {
			// ELOOP: a link that resolution did not follow (dangling, or planted after it).
			throw errno == ELOOP ? changed : failure(errno)
		}
		defer { if original >= 0 { close(original) } }
		if original >= 0, fstat(original, &originalInfo) != 0 {
			throw failure(errno)
		}

		let expected: FileBinding
		switch (binding, original >= 0) {
		case (.absent, false), (.unknown, false):
			expected = .absent
		case (.unknown, true):
			expected = FileBinding(originalInfo)
		case (.file, true) where FileBinding(originalInfo) == binding:
			expected = binding
		default:
			throw changed
		}

		if original >= 0 {
			// A directory would be swapped for the file and lost; nothing else is a document either.
			guard originalInfo.st_mode & S_IFMT == S_IFREG, faccessat(folder, name, W_OK, 0) == 0 else {
				throw DocumentIOError.notWritable(path: path)
			}
		}
		if case let .reported(available) =
			freeSpace ?? volumeFreeSpace(of: URL(fileURLWithPath: folderPath, isDirectory: true)),
			available < Int64(bytes.count)
		{
			throw DocumentIOError.notEnoughRoom(
				path: path, needed: Int64(bytes.count), available: available)
		}

		let stageName = ".tessera-\(UUID().uuidString)"
		let stage = try makeStagingDirectory(
			in: folder, named: stageName, folderPath: url.deletingLastPathComponent().path)
		// `doc` in the staging directory is removed when the save ends, unless an undone swap failed
		// and it is someone else's file.
		var keepsStagedEntry = false
		defer {
			if !keepsStagedEntry {
				unlinkat(stage, "doc", 0)
			}
			removeStagingDirectory(stage, named: stageName, in: folder)
		}

		// A new file is created 0666 so the umask applies as a plain create would; the staging
		// directory, not the mode, keeps it private until it is in place.
		let staged = try writeStagedFile(
			bytes, in: stage, mode: original >= 0 ? 0o600 : 0o666, path: path)
		defer { close(staged.descriptor) }
		try step?(.staged)
		if original >= 0 {
			try copyMetadata(from: original, info: originalInfo, to: staged.descriptor, path: path)
		}

		/// The swap step's errno: the hook's stand-in when it throws one, the system call's otherwise.
		func rename(_ flags: Int32) throws -> Int32 {
			do {
				try step?(.swap)
			} catch let error as POSIXError {
				return error.code.rawValue
			} catch {
				throw DocumentIOError.writeFailed(path: path, reason: "\(error)")
			}
			return renameatx_np(stage, "doc", folder, name, UInt32(flags)) == 0 ? 0 : errno
		}
		/// A volume without the swap: the name is checked once more through the folder's descriptor,
		/// then renamed over. The window between the two calls is the one VIEW-EXT-1's limits name.
		func checkedRename() throws {
			var now = stat()
			let present = fstatat(folder, name, &now, AT_SYMLINK_NOFOLLOW) == 0
			guard present ? FileBinding(now) == expected : (errno == ENOENT && expected == .absent)
			else {
				throw changed
			}
			guard renameat(stage, "doc", folder, name) == 0 else { throw failure(errno) }
		}

		if expected == .absent {
			switch try rename(RENAME_EXCL) {
			case 0: break
			case EEXIST: throw changed
			case ENOTSUP: try checkedRename()
			case let code: throw failure(code)
			}
		} else {
			switch try rename(RENAME_SWAP) {
			case 0:
				var out = stat()
				guard fstatat(stage, "doc", &out, AT_SYMLINK_NOFOLLOW) == 0, FileBinding(out) == expected
				else {
					// Not the bound file: put it back. If even that fails, its entry stays in the
					// staging directory rather than being deleted.
					keepsStagedEntry = renameatx_np(stage, "doc", folder, name, UInt32(RENAME_SWAP)) != 0
					throw changed
				}
			case ENOTSUP:
				try checkedRename()
			case let code:
				throw failure(code)
			}
		}
		try step?(.written)
		return staged.binding
	}

	/// The real folder and the final name `url` names now. `following` is false for a kept deletion
	/// and a Save As onto nothing: the name is then taken as written, so an entry planted there is a
	/// change, never a link to follow.
	private static func resolve(_ url: URL, following: Bool) throws -> (folder: String, name: String) {
		func real(_ path: String) -> String? {
			guard let resolved = realpath(path, nil) else { return nil }
			defer { free(resolved) }
			return String(cString: resolved)
		}
		if following, let target = real(url.path) {
			let resolved = target as NSString
			return (resolved.deletingLastPathComponent, resolved.lastPathComponent)
		}
		guard let folder = real(url.deletingLastPathComponent().path) else {
			throw DocumentIOError.writeFailed(path: url.path, reason: String(cString: strerror(errno)))
		}
		return (folder, url.lastPathComponent)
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
	/// directory is opened `O_NOFOLLOW`, must be a directory this user owns (not one swapped in
	/// between the two calls), and loses any ACL it inherited before anything is created inside it.
	/// From then on nobody else can look a name up in it, so nobody can open, read or replace the
	/// staged file by name, and a descriptor opened on the directory before the clear cannot look one
	/// up either (hardening K7, findings 2 and 3).
	static func makeStagingDirectory(in folder: Int32, named name: String, folderPath: String) throws -> Int32 {
		let path = (folderPath as NSString).appendingPathComponent(name)
		guard mkdirat(folder, name, 0o700) == 0 else {
			if errno == EEXIST {
				throw DocumentIOError.writeFailed(path: path, reason: "the name is already taken")
			}
			throw DocumentIOError.directoryNotWritable(path: folderPath)
		}
		let stage = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
		var info = stat()
		guard stage >= 0, fstat(stage, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
			info.st_uid == geteuid()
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

	/// Creates `doc` in the staging directory with `O_CREAT | O_EXCL | O_NOFOLLOW`, clears any ACL,
	/// writes every byte and fsyncs, all through the descriptor that created it. Returns that
	/// descriptor, still open for the metadata, and the file's binding.
	private static func writeStagedFile(
		_ bytes: Data, in stage: Int32, mode: mode_t, path: String
	) throws -> (descriptor: Int32, binding: FileBinding) {
		let descriptor = openat(
			stage, "doc", O_CREAT | O_EXCL | O_NOFOLLOW | O_WRONLY | O_CLOEXEC, mode)
		guard descriptor >= 0 else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		do {
			try clearInheritedACL(of: descriptor, path: path)
			try writeAll(bytes, toDescriptor: descriptor, path: path)
			var info = stat()
			guard fsync(descriptor) == 0, fstat(descriptor, &info) == 0 else {
				throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
			}
			return (descriptor, FileBinding(info))
		} catch {
			close(descriptor)
			throw error
		}
	}

	/// The original's ACL, extended attributes (`fcopyfile`), group, permission bits, hidden and
	/// no-dump flags, and creation date, onto the staged file: what `replaceItemAt` kept. The ACL is
	/// copied whole, entries the original inherited included, which `COPYFILE_ACL` leaves out. Not
	/// `COPYFILE_STAT`, which would also give the new file the original's modification time. A volume
	/// without ACLs or extended attributes answers ENOTSUP and has nothing to keep; the creation
	/// date is kept where the volume takes it.
	private static func copyMetadata(
		from original: Int32, info: stat, to staged: Int32, path: String
	) throws {
		func failure() -> DocumentIOError {
			.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		// ENOENT: the original has no ACL, and the staged file's is already empty.
		if let acl = acl_get_fd_np(original, ACL_TYPE_EXTENDED) {
			defer { acl_free(UnsafeMutableRawPointer(acl)) }
			guard acl_set_fd_np(staged, acl, ACL_TYPE_EXTENDED) == 0 else { throw failure() }
		} else if errno != ENOENT, errno != ENOTSUP {
			throw failure()
		}
		guard fcopyfile(original, staged, nil, copyfile_flags_t(COPYFILE_XATTR)) == 0 || errno == ENOTSUP
		else {
			throw failure()
		}
		// The group, where the user belongs to it (a new file takes the folder's); EPERM otherwise, and
		// the folder's group stays, as it would for any other program's save.
		guard fchown(staged, uid_t.max, info.st_gid) == 0 || errno == EPERM || errno == ENOTSUP else {
			throw failure()
		}
		guard fchmod(staged, info.st_mode & 0o777) == 0 else { throw failure() }
		let flags = info.st_flags & UInt32(UF_NODUMP | UF_HIDDEN)
		guard flags == 0 || fchflags(staged, flags) == 0 else { throw failure() }
		var list = attrlist()
		list.bitmapcount = u_short(ATTR_BIT_MAP_COUNT)
		list.commonattr = attrgroup_t(ATTR_CMN_CRTIME)
		var created = info.st_birthtimespec
		_ = fsetattrlist(staged, &list, &created, MemoryLayout<timespec>.size, 0)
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
	/// negative result is a failure: the caller cleans up.
	private static func writeAll(_ bytes: Data, toDescriptor descriptor: Int32, path: String) throws {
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
